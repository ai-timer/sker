use sker_schema::{
    AgentCredential, ConsultTraceEntry, CredentialIssuer, HashDigest, SemanticVerdict, Timestamp,
    credential_blake3,
};

/// Issues a local credential bound to the finalized diff and immutable bundle.
pub fn issue(
    bundle_sha256: HashDigest,
    diff_tree_hash: HashDigest,
    consult_trace: Vec<ConsultTraceEntry>,
    semantic_verdicts: Vec<SemanticVerdict>,
    issuer: CredentialIssuer,
    created_at: Timestamp,
) -> Result<AgentCredential, String> {
    let mut credential = AgentCredential {
        schema_version: "sker.agent-credential/v1".into(),
        bundle_sha256,
        diff_tree_hash,
        consult_trace,
        semantic_verdicts,
        issuer,
        created_at,
        credential_blake3: HashDigest::new("0".repeat(64))
            .map_err(|error| format!("credential digest is invalid: {error}"))?,
    };
    if credential
        .consult_trace
        .iter()
        .any(|trace| trace.consult_id.trim().is_empty())
    {
        return Err("consult trace identity is invalid".into());
    }
    if credential
        .semantic_verdicts
        .iter()
        .any(|verdict| verdict.declaration.trim().is_empty() || verdict.declaration.len() > 4000)
    {
        return Err("semantic verdict declaration is invalid".into());
    }
    let digest = credential_blake3(&credential).map_err(|error| error.to_string())?;
    credential.credential_blake3 = HashDigest::new(digest)
        .map_err(|error| format!("credential digest is invalid: {error}"))?;
    Ok(credential)
}
