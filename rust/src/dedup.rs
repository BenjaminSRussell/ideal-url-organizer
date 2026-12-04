//! Rust port of `src/organizers/method_16_canonical_deduplication.py`.
//!
//! Groups input URLs by canonical form and reports duplicate groups. Field
//! names in [`DedupSummary`] match the keys of the Python `summary.json`, so
//! the serialized output stays comparable with the existing pipeline.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::canonical::{CanonicalError, Canonicalizer};

/// Result of grouping URLs by canonical form.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DedupReport {
    /// Canonical URL mapped to the indices (into the input) that share it.
    pub canonical_map: BTreeMap<String, Vec<usize>>,
    /// Inputs that failed to parse, with their index. The Python original
    /// would raise here; Rust keeps going and reports them instead.
    pub invalid: Vec<(usize, CanonicalError)>,
}

impl DedupReport {
    /// Canonicalize every input and group the indices by canonical form.
    pub fn build<I, S>(canonicalizer: &Canonicalizer, urls: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut report = Self::default();
        for (index, url) in urls.into_iter().enumerate() {
            match canonicalizer.canonicalize(url.as_ref()) {
                Ok(canonical) => report
                    .canonical_map
                    .entry(canonical)
                    .or_default()
                    .push(index),
                Err(err) => report.invalid.push((index, err)),
            }
        }
        report
    }

    /// Groups with more than one member, as `(canonical_url, indices)`.
    pub fn duplicates(&self) -> impl Iterator<Item = (&str, &[usize])> {
        self.canonical_map
            .iter()
            .filter(|(_, members)| members.len() > 1)
            .map(|(canonical, members)| (canonical.as_str(), members.as_slice()))
    }

    /// Counts in the same shape as the Python `summary.json`.
    pub fn summary(&self) -> DedupSummary {
        let mut summary = DedupSummary {
            method: "canonical_deduplication",
            total_original_urls: self.invalid.len(),
            total_canonical_urls: self.canonical_map.len(),
            unique_urls: 0,
            duplicate_groups: 0,
            total_duplicates: 0,
            deduplication_savings: 0,
            invalid_urls: self.invalid.len(),
        };
        for members in self.canonical_map.values() {
            summary.total_original_urls += members.len();
            if members.len() == 1 {
                summary.unique_urls += 1;
            } else {
                summary.duplicate_groups += 1;
                summary.total_duplicates += members.len();
                summary.deduplication_savings += members.len() - 1;
            }
        }
        summary
    }
}

/// Serializable counts. `invalid_urls` is an addition to the Python keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DedupSummary {
    pub method: &'static str,
    pub total_original_urls: usize,
    pub total_canonical_urls: usize,
    pub unique_urls: usize,
    pub duplicate_groups: usize,
    pub total_duplicates: usize,
    pub deduplication_savings: usize,
    pub invalid_urls: usize,
}
