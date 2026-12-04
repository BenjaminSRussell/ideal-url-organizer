//! `url-organizer-core`: Rust port of the URL canonicalization and
//! canonical-deduplication core of `ideal-url-organizer` (Phase 1 of the
//! Rust migration; see `RUST_MIGRATION.md` at the repository root).

pub mod canonical;
pub mod dedup;

pub use canonical::{
    domain_parts, normalize_path_encoding, CanonicalError, Canonicalizer, DomainParts, ParsedUrl,
    Query, DEFAULT_TRACKER_PARAMS,
};
pub use dedup::{DedupReport, DedupSummary};
