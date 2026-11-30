use anyhow::{Context, Result, bail};
use sker_schema::{RuleBundle, RuleEntry};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn find_repo(path: &Path) -> Result<PathBuf> {
    let p = fs::canonicalize(path)
        .with_context(|| format!("repository not found: {}", path.display()))?;
    if p.is_file()
        && let Some(parent) = p.parent()
    {
        return Ok(parent.to_path_buf());
    }
    if !p.is_dir() {
        bail!("repository path is not a directory")
    };
    Ok(p)
}
pub fn load_rules(repo: &Path) -> Result<Vec<RuleEntry>> {
    let mut files = Vec::new();
    let rules = repo.join(".sker/rules");
    if rules.exists() {
        collect_rules(&rules, &mut files)?;
    }
    let playbook = repo.join(sker_schema::PLAYBOOK_CONFIG_FILE);
    if playbook.exists() {
        let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_slice(
            &fs::read(&playbook).with_context(|| format!("reading {}", playbook.display()))?,
        )?;
        if let Some(list) = cfg.get("rules").and_then(|v| v.as_sequence()) {
            for p in list {
                if let Some(s) = p.as_str() {
                    let rule_path = repo.join(s);
                    if !files.contains(&rule_path) {
                        files.push(rule_path);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for f in files {
        let b = fs::read(&f).with_context(|| format!("reading {}", f.display()))?;
        let mut entry: RuleEntry = serde_yaml_ng::from_slice(&b)
            .with_context(|| format!("parsing rule {}", f.display()))?;
        let det_ref = entry
            .detector
            .as_deref()
            .or_else(|| entry.signals.iter().find_map(|s| s.detector.as_deref()));
        if let Some(det_path) = det_ref
            && entry.detector_content.is_none()
        {
            let p1 = repo.join(det_path);
            let p2 = f.parent().map(|p| p.join(det_path));
            let p3 = f
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.join(det_path));
            let content = if p1.exists() {
                fs::read_to_string(&p1).ok()
            } else if let Some(ref p) = p2.filter(|p| p.exists()) {
                fs::read_to_string(p).ok()
            } else if let Some(ref p) = p3.filter(|p| p.exists()) {
                fs::read_to_string(p).ok()
            } else if det_path.contains('\n')
                || (det_path.contains(':')
                    && !det_path.ends_with(".yaml")
                    && !det_path.ends_with(".yml"))
            {
                Some(det_path.to_string())
            } else {
                None
            };
            if let Some(c) = content {
                entry.detector_content = Some(c);
            }
        }
        out.push(entry);
    }
    Ok(out)
}
fn collect_rules(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect_rules(&p, files)?
        } else if p.extension().is_some_and(|x| x == "yaml" || x == "yml") {
            files.push(p)
        }
    }
    files.sort();
    Ok(())
}
pub fn bundle(repo: &Path) -> Result<RuleBundle> {
    bundle_with_override(repo, None)
}

pub fn bundle_with_override(repo: &Path, bundle_override: Option<&Path>) -> Result<RuleBundle> {
    if let Some(path) = bundle_override {
        let archive = if path.is_dir() {
            path.join("bundle.rkyv")
        } else {
            path.to_path_buf()
        };
        let bytes = fs::read(&archive)
            .with_context(|| format!("reading bundle archive {}", archive.display()))?;
        return sker_schema::validate_bundle_archive(&bytes)
            .map_err(|error| anyhow::anyhow!("corrupt bundle archive: {error}"));
    }
    sker_schema::load_verified_bundle(repo)
        .map_err(|error| anyhow::anyhow!("{error}; run `sker compile`"))
}
pub fn atomic_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("report");
    let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let data = serde_json::to_vec_pretty(value)?;
    let result = (|| {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
pub fn load_baseline(repo: &Path) -> Result<Vec<sker_schema::BaselineItem>> {
    let p = repo.join(".sker/baseline.json");
    if !p.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}
