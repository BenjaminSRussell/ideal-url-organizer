//! Port of the bits of `src/core/config.py` the organizers use.
use anyhow::{Context, Result, bail};
use std::path::Path;

pub fn tracker_params(path: &Path) -> Result<Vec<String>> {
    if !path.exists() {
        bail!("Config file not found: {}", path.display());
    }
    let text = std::fs::read_to_string(path)?;
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).context("invalid YAML config")?;
    let list = v.get("url_parsing").and_then(|x| x.get("tracker_params")).and_then(|x| x.as_sequence());
    Ok(list.map(|s| s.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default())
}
