//! Port of `server/config.py`: reads `server/config.yaml` and resolves the `rust_sitemap` binary.
use super::SidecarError;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DEFAULT_CONFIG_PATH: &str = "server/config.yaml";

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub rust_sitemapper_repo: PathBuf,
}

/// Python `Path.expanduser()` for a leading `~`.
pub fn expand_user(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    let rest = if s == "~" { Some("") } else { s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) };
    match rest {
        Some(rest) => {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join(rest)
        }
        None => p.to_path_buf(),
    }
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// `ServerConfig.rust_sitemap_binary`: the newer of target/release and target/debug.
pub fn rust_sitemap_binary(repo: &Path) -> Result<PathBuf, SidecarError> {
    let candidates: Vec<PathBuf> = ["release", "debug"]
        .iter()
        .map(|profile| repo.join("target").join(profile).join("rust_sitemap"))
        .filter(|p| p.exists())
        .collect();
    if candidates.is_empty() {
        return Err(SidecarError::FileNotFound(format!(
            "No rust_sitemap binary found under {}/target/{{release,debug}}. Build it first with `cargo build` (or `cargo build --release`) in that repo.",
            repo.display()
        )));
    }
    // Python's max() keeps the first of equal keys, so release wins a tie.
    let mut best = candidates[0].clone();
    let mut best_time = mtime(&best);
    for c in candidates.iter().skip(1) {
        let t = mtime(c);
        if t > best_time {
            best = c.clone();
            best_time = t;
        }
    }
    Ok(best)
}

/// `load_config`: a missing file is a FileNotFoundError; a missing key is a ValueError.
pub fn load_config(path: &Path) -> Result<ServerConfig, SidecarError> {
    if !path.exists() {
        return Err(SidecarError::FileNotFound(format!(
            "{} not found. Copy server/config.yaml.example to server/config.yaml and set rust_sitemapper_repo.",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path)?;
    let raw: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).map_err(|e| SidecarError::Other(e.to_string()))?;
    let repo = match &raw {
        serde_yaml_ng::Value::Mapping(m) => m.get("rust_sitemapper_repo"),
        serde_yaml_ng::Value::Null => None,
        _ => None,
    };
    let Some(repo) = repo else {
        return Err(SidecarError::Other(format!("{} is missing required key 'rust_sitemapper_repo'", path.display())));
    };
    let repo = repo.as_str().ok_or_else(|| SidecarError::Other("rust_sitemapper_repo must be a string".into()))?;
    Ok(ServerConfig { rust_sitemapper_repo: expand_user(Path::new(repo)) })
}
