#![recursion_limit = "512"]
//! AttoIndex: an incremental, compiler-native semantic index for AttoLang.
//!
//! Compilers emit `atto-index-facts-v1` JSONL for one unit (source file) at
//! a time (`attoc --index OUT`). This crate ingests those facts into a SQLite
//! store where every row belongs to exactly one unit and every edge refers to
//! a qualified *key*, never a row id. Re-indexing a changed unit therefore
//! replaces only that unit's rows; nothing else is rewritten.
//!
//! See `docs/FACTS_V1.md` (wire format), `docs/STORE.md` (schema and
//! incrementality) and `docs/QUERIES.md` (CLI / MCP tool surface).

pub mod agent_diagnostics;
pub mod diagnostic_bank;
mod diagnostic_editor;
pub mod agent_edit_plan;
pub mod agent_evidence;
pub mod agent_profile;
pub mod agent_scalar_rewrite;
pub mod agents;
pub mod code_map;
pub mod code_scan;
pub mod columnar;
pub mod console;
pub mod coverage;
pub mod dependencies;
pub mod scalar_impact;
pub mod dependency_store;
pub mod escape_manifest;
pub mod escape_reference;
pub mod escape_store;
pub mod facts;
pub mod history;
pub mod history_cochange;
pub mod history_eval;
pub mod history_fn;
pub mod history_merge;
pub mod introduced;
pub mod incremental_reachability;
pub mod ingest;
pub mod jev;
pub mod local_aql;
pub mod mcp;
pub mod observed;
/// Candidate finite ontology interchange decoder; no fact authority.
pub mod ontology_finite;
pub mod parity;
pub mod pr;
pub mod process;
pub mod proof_receipts;
pub mod proof_reference;
pub mod query;
pub mod questions;
pub mod races;
pub mod runs;
pub mod signals;
pub mod store;
pub mod update;
pub mod vector;
pub mod vendored;
pub mod web_queries;

pub type Result<T> = std::result::Result<T, String>;

pub(crate) fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub mod aql;
mod query_budget;
pub use query_budget::QueryControl;
mod scan_admission;
pub use scan_admission::{scan_status, ScanStatus};
pub(crate) mod strict_json;
pub mod wal;

mod compiler_watchdog;

pub mod error_flow_reference;

pub mod error_site_sidecar;

pub mod error_call_sidecar;

pub mod error_inventory_store;

mod checked_census;
pub mod error_query;

// Host-only reference; never promotes a partial error inventory to a proof.
pub mod error_obligation_reference;

// Annotation-only child of the admitted partial path inventory.
pub mod error_obligation_sidecar;

/// Structural nominal matching only; no compiler proof or discharge authority.
pub mod nominal_snapshot_reference;

/// Bounded structural claim/discharge reference; no proof authority.
pub mod nominal_claim_ledger;

/// Restricted structural path replay; never a compiler proof.
pub mod nominal_path_replay;

/// Bounded host-only occurrence reference; not production lifetime evidence.
pub mod nominal_occurrence_ledger;

/// Structural claim ledger; does not certify actual handler or recovery correspondence.
pub mod nominal_claim_reference;

pub mod vector_entities;
pub mod vector_facts;
pub mod vector_git;
pub mod vector_retrieval;
pub mod vector_snapshot;
/// Explicit typed retrieval-to-decision integration.
pub mod vector_decision;

/// Host-only hybrid retrieval and decision ranking; no proof authority.
pub mod hybrid_rank;

/// Host decision-provider boundary; no built-in network transport.
pub mod decision_provider;

/// Host-side semantic scope invalidation planner.
pub mod diagnostic_scope;
mod package_scopes;

/// Candidate persistent diagnostic edge index.
pub mod diagnostic_edges;
pub mod diagnostics;

#[cfg(test)]
mod htap_grouped_tests;

#[cfg(test)]
mod publication_tests;
