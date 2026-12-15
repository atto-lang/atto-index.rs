# Native ontology index pilot

The source of built-in ontology declarations is AttoLang, not Rust. The
`ontologies/software_engineering.atto` design fixture uses the contextual
`define ontology` syntax proposed by merged atto-spec #831. Compiler
acceptance, exact grammar and artifact generation are NOT_EXECUTED. Do not
silently translate these declarations with an ad hoc parser.

The host decoder implements the candidate finite positive byte subset of
atto-spec #847 at head 956f83e79281e385eb2f49978cff6fd3fa91d035.
It validates framing, canonical ordering, unique declarations, ground facts,
relation arity, nominal type labels, positive range-restricted rules and
resource caps. It does not evaluate closure, parse source, load files,
establish completeness, authenticate provenance, publish facts or grant authority.
This subset cannot faithfully encode all concept/ontology semantics; do not
claim a lossless projection of native declarations. Require explicit compiler
projection and loss metadata before use. No duplicate ontology wire format.

Next: reconcile with #847 and the JVM/native validators (#3882/#2434);
run the common 2588-row byte corpus on this independent Rust implementation;
implement a compiler emitter, snapshot-bound typed ingestion, and deterministic
closure with explicit budgets. Integrate with #54 vector retrieval and #195
hybrid rank results; ontology-derived search hints must never be represented
as compiler facts or verified proofs. #193 owns proof queries.

Test: cargo test --locked --lib ontology_finite. Four test functions including
512 graph cases and duplicate mutants; NOT_EXECUTED. No guest dependencies,
new crate dependencies, network or source disclosure.
