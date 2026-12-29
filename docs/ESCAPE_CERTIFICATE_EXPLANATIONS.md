# Ranked escape explanations (proposed reference API)

The graph verifier checks the least fixed point of asserted retention facts. The
shortest verifier additionally requires every edge carrying a boundary bit to
satisfy d(target) <= d(source)+1. Seed ranks are zero. The ordinary verifier
requires every claimed nonseed to have a strictly smaller ranked predecessor.
Consequently every claimed rank is at least the shortest path length (induct on
rank), and the edge inequalities along every real seed path show it is at most
the shortest path length. The two inequalities establish exact shortest ranks.
The graph may contain cycles. Empty graphs and disconnected nodes are valid.

Explanation outcomes:
- RetentionPath: a seed-to-target shortest path, ordered holder to referent.
  At each step choose the lowest predecessor ordinal among edges that decrease
  the rank by exactly one. Duplicate edges and permutations do not affect output.
- PartialCoverage: conservative UNKNOWN from an incomplete graph; not an observed
  escape path.
- NoKnownPath(partial): no path for this particular bit within the supplied graph;
  when partial is true it is not a negative source-level claim. Even a complete
  graph's per-boundary absence does not alone authorize placement.

Graph ordinals are local to a snapshot. A future wire representation must bind
ordered stable IDs, kinds, edges, roots, completeness and exact producer/source/
dependency identity, and reject stale or mismatched input. Do not compare paths
across backends before remapping to common stable semantic identities. These
APIs are library reference operations, not live CLI/MCP/AQL or compiler facts.

Source-free independent bounded V8 audit: every directed graph on three nodes
(512), every seed set (8), all rank assignments (64): 262144 assignments,
4096 shortest certificates accepted, 258048 rejected, 2688 valid but
non-shortest witnesses rejected. Independent Floyd-Warshall distances matched
all accept/reject decisions; 9216 returned paths checked, 12288 target-order
invariance checks (reverse order plus duplicate edges). This is not Rust
execution, extraction completeness, machine-code refinement or guest parity.
