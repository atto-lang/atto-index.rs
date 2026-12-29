# Native ontology index pilot

The source of built-in ontology declarations is AttoLang, not Rust. The
`ontologies/software_engineering.atto` design fixture uses the contextual
`define ontology` syntax proposed by merged atto-spec #831. Compiler
acceptance, exact grammar and artifact generation are NOT_EXECUTED. Do not
silently translate these declarations with an ad hoc parser.

The host decoder implements the candidate finite positive byte subset of
atto-spec #847 at head e1abeab8b88fd093499b59a768ad1d052edab7c5.
It validates framing, canonical ordering, unique declarations, ground facts,
relation arity, nominal type labels, positive range-restricted rules and
resource caps. The bounded positive closure reference evaluates only successfully decoded canonical bytes; it separates asserted and derived facts and returns no partial closure on budget exhaustion. It does not parse source, load files, establish completeness, authenticate provenance, publish facts or grant authority.
This subset cannot faithfully encode all concept/ontology semantics; do not
claim a lossless projection of native declarations. Require explicit compiler
projection and loss metadata before use. No duplicate ontology wire format.

Next: reconcile with #847 and the JVM/native validators (#3882/#2434);
run the common 2588-row byte corpus on this independent Rust implementation;
implement a compiler emitter and snapshot-bound typed ingestion; qualify the new deterministic closure implementation. Integrate with #54 vector retrieval and #195
hybrid rank results; ontology-derived search hints must never be represented
as compiler facts or verified proofs. #193 owns proof queries.

Test: cargo test --locked --lib ontology_finite; cargo run --locked --example ontology_finite_check with the pinned 2588-row fixture corpus. Six Rust test functions include 512 graph cases, duplicate mutants, and a separate 512-graph Warshall oracle. Rust execution remains NOT_EXECUTED. Z3 4.13.3 executed formal/ontology_three_node_closure.smt2 (blob 1630673585ca66305ae0cb9ca2cf5736e7a3216c): 3 UNSAT properties (extensivity, fixed point, least closed superset) and 2 SAT mutation controls for the three-node reachability model. This does not establish general Datalog or implementation refinement. No guest dependencies, new crate dependencies, network or source disclosure.
