//! Port of `src/organizers/registry.py`: the method registry and `docs/METHODS.md` rendering.
//! The Python version reads each module with `ast`; this port finds the first top-level class and its
//! docstring textually (see `class_and_doc`). `tests/parity/run_registry_parity.py` checks the output
//! against the Python registry for every module in the repo.
use anyhow::Result;
use serde::Serialize;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MethodInfo {
    pub id: String,
    pub module: String,
    pub description: String,
    pub status: String,
    pub class_name: String,
}

/// `_module_status`: stub when under a `stubs` directory or when the text says NotImplementedError.
/// (The Python version also checks for "TODO: stub" after lower-casing, which can never match; mirrored.)
fn module_status(path: &Path) -> &'static str {
    if path.components().any(|c| matches!(c, Component::Normal(s) if s == "stubs")) {
        return "stub";
    }
    let Ok(bytes) = fs::read(path) else {
        return "implemented";
    };
    let lower = String::from_utf8_lossy(&bytes).to_lowercase();
    if lower.contains("notimplementederror") || lower.contains("status = \"stub\"") { "stub" } else { "implemented" }
}

fn identifier(s: &str) -> String {
    s.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect()
}

/// Content of the docstring that starts at `line` (which must begin with a string literal), if any.
fn docstring_text(lines: &[&str], start: usize) -> Option<String> {
    let first = lines.get(start)?.trim_start();
    let rest = first.trim_start_matches(['r', 'R', 'u', 'U']);
    let (quote, after) = if let Some(r) = rest.strip_prefix("\"\"\"") {
        ("\"\"\"", r)
    } else if let Some(r) = rest.strip_prefix("'''") {
        ("'''", r)
    } else {
        match rest.chars().next()? {
            c @ ('"' | '\'') => (if c == '"' { "\"" } else { "'" }, &rest[1..]),
            _ => return None,
        }
    };
    if let Some(end) = after.find(quote) {
        return Some(after[..end].to_string());
    }
    let mut text = after.to_string();
    for line in &lines[start + 1..] {
        if let Some(end) = line.find(quote) {
            text.push('\n');
            text.push_str(&line[..end]);
            return Some(text);
        }
        text.push('\n');
        text.push_str(line);
    }
    None
}

/// `_class_and_doc`: the first top-level class and the first line of its docstring.
/// Without a class: the file stem with underscores as spaces. Unreadable: empty strings.
fn class_and_doc(path: &Path) -> (String, String) {
    let Ok(bytes) = fs::read(path) else {
        return (String::new(), String::new());
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let Some(idx) = lines.iter().position(|l| l.starts_with("class ")) else {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return (String::new(), stem.replace('_', " "));
    };
    let name = identifier(&lines[idx]["class ".len()..]);
    // The body starts after the header line; skip blank and comment lines before the first statement.
    let mut body = idx + 1;
    while body < lines.len() && (lines[body].trim().is_empty() || lines[body].trim_start().starts_with('#')) {
        body += 1;
    }
    let doc = if body < lines.len() { docstring_text(&lines, body) } else { None }.unwrap_or_default();
    let first_line = doc.trim().lines().next().map(|l| l.trim().to_string());
    let desc = match first_line {
        Some(l) if !l.is_empty() => l,
        _ => name.clone(),
    };
    (name, desc)
}

/// `iter_method_modules`: `method_*.py` in the organizers directory, then `stubs/*.py` (no leading underscore).
fn iter_method_modules(org_dir: &Path) -> Vec<PathBuf> {
    let mut out = sorted_py(org_dir, |n| n.starts_with("method_"));
    let stubs = org_dir.join("stubs");
    if stubs.is_dir() {
        out.extend(sorted_py(&stubs, |n| !n.starts_with('_')));
    }
    out
}

fn sorted_py(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let n = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            n.ends_with(".py") && keep(&n)
        })
        .collect();
    // Python sorts Path objects; on Windows that comparison is case-insensitive.
    let key = |p: &PathBuf| {
        let n = p.to_string_lossy().into_owned();
        if cfg!(windows) { n.to_lowercase() } else { n }
    };
    paths.sort_by_key(key);
    paths
}

/// `discover_methods`: one entry per organizer module, in registry order.
pub fn discover_methods(repo_root: &Path) -> Vec<MethodInfo> {
    let src = repo_root.join("src");
    let org_dir = src.join("organizers");
    let mut methods = Vec::new();
    for path in iter_method_modules(&org_dir) {
        let rel = path.strip_prefix(&src).unwrap_or(&path).with_extension("");
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let module = format!("src.{}", parts.join("."));
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let in_stubs = path.parent().and_then(Path::file_name).is_some_and(|n| n == "stubs");
        let id = if in_stubs { format!("stub_{stem}") } else { stem };
        let (class_name, mut description) = class_and_doc(&path);
        let status = module_status(&path).to_string();
        if description.is_empty() {
            description = id.replace('_', " ");
        }
        methods.push(MethodInfo { id, module, description, status, class_name });
    }
    methods
}

/// `render_methods_md`: the METHODS.md table with its totals line.
pub fn render_methods_md(methods: &[MethodInfo]) -> String {
    let mut lines: Vec<String> = vec![
        "# Organization methods registry".into(),
        String::new(),
        "Auto-generated from `src/organizers/` — do not edit by hand. Regenerate with `python -m src.organizers.registry`.".into(),
        String::new(),
        "| id | module | status | description |".into(),
        "|----|--------|--------|-------------|".into(),
    ];
    for m in methods {
        let desc = m.description.replace('|', "\\|");
        lines.push(format!("| `{}` | `{}` | {} | {} |", m.id, m.module, m.status, desc));
    }
    lines.push(String::new());
    let implemented = methods.iter().filter(|m| m.status == "implemented").count();
    let stub = methods.iter().filter(|m| m.status == "stub").count();
    lines.push(format!("_Total: {} methods ({implemented} implemented, {stub} stub)._", methods.len()));
    lines.push(String::new());
    lines.join("\n")
}

/// Path of `docs/METHODS.md` under the repo root.
pub fn methods_md_path(repo_root: &Path) -> PathBuf {
    repo_root.join("docs").join("METHODS.md")
}

/// `write_methods_md`: Python text mode writes CRLF on Windows.
pub fn write_methods_md(repo_root: &Path) -> Result<PathBuf> {
    let out = methods_md_path(repo_root);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let md = render_methods_md(&discover_methods(repo_root));
    let text = if cfg!(windows) { md.replace('\n', "\r\n") } else { md };
    fs::write(&out, text)?;
    Ok(out)
}

/// `main(['--check'])`: 0 when the file matches the rendering (universal newlines), 1 on drift.
pub fn check_methods_md(repo_root: &Path) -> i32 {
    let md = render_methods_md(&discover_methods(repo_root));
    let path = methods_md_path(repo_root);
    let current = fs::read_to_string(&path).ok().map(|t| t.replace("\r\n", "\n"));
    if current.as_deref() == Some(md.as_str()) {
        println!("METHODS.md up to date");
        0
    } else {
        println!("METHODS.md drift — run: python -m src.organizers.registry --write");
        1
    }
}
