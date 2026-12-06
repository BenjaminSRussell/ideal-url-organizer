//! Python value semantics over `serde_json::Value`, for the report generators: `str()`, `repr()`,
//! `round()`, `format(x, ',')`, `str.title()`, `str.capitalize()`, `dict.get()`.
use crate::pyjson::float_repr;
use anyhow::{Result, bail};
use serde_json::Value;

/// Python `str(v)`.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => float_repr(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => py_repr(v),
    }
}

/// Python `repr(v)` for JSON-shaped values.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            format!("{{{}}}", o.iter().map(|(k, x)| format!("'{k}': {}", py_repr(x))).collect::<Vec<_>>().join(", "))
        }
        other => py_str(other),
    }
}

/// Python `format(v, ',')` for an int (and integral-looking floats, as Python prints them).
pub fn comma(v: &Value) -> Result<String> {
    let s = match v {
        Value::Number(n) if n.is_i64() => n.as_i64().unwrap_or_default().to_string(),
        Value::Number(n) => {
            let r = float_repr(n.as_f64().unwrap_or(f64::NAN));
            if r.contains('e') || r.contains("inf") || r.contains("NaN") {
                bail!("comma format of {r} not supported");
            }
            r
        }
        other => bail!("comma format of non-number {other}"),
    };
    let (sign, digits) = match s.strip_prefix('-') {
        Some(d) => ("-", d.to_string()),
        None => ("", s.clone()),
    };
    let (int_part, frac) = match digits.split_once('.') {
        Some((i, f)) => (i.to_string(), format!(".{f}")),
        None => (digits.clone(), String::new()),
    };
    let mut out = String::new();
    for (i, c) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    Ok(format!("{sign}{out}{frac}"))
}

/// Python `round(v, nd)`: ints are returned unchanged, floats are rounded half-even on their exact value.
pub fn round(v: &Value, nd: usize) -> Result<Value> {
    match v {
        Value::Number(n) if n.is_i64() => Ok(v.clone()),
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            Ok(Value::from(format!("{x:.nd$}").parse::<f64>()?))
        }
        Value::Bool(b) => Ok(Value::from(i64::from(*b))),
        other => bail!("round of non-number {other}"),
    }
}

/// Numeric value as f64 (ints and floats); other types are an error (Python would raise TypeError).
pub fn num(v: &Value) -> Result<f64> {
    match v {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        other => bail!("expected a number, got {other}"),
    }
}

/// Python `str.title()`.
pub fn title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_cased = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev_cased {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_cased = true;
        } else {
            out.push(c);
            prev_cased = false;
        }
    }
    out
}

/// Python `str.capitalize()`.
pub fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars.flat_map(|c| c.to_lowercase())).collect(),
    }
}

/// Python `d.get(k, default)` on a JSON object; a non-object receiver returns the default.
pub fn get(v: &Value, k: &str, default: Value) -> Value {
    v.get(k).cloned().unwrap_or(default)
}

/// Python `list(v)` for a JSON array; anything else gives an empty list.
pub fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

/// Python `s[:n]` by code points.
pub fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
