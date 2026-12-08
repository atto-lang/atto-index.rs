# Escape analysis graph v1 (proposed compiler/index contract)

Status: host reference only; no live producer, DB admission, proof certificate,
CLI/MCP integration, or guest optimization qualification. Extends
[conformance #669](https://github.com/atto-lang/atto-platform-conformance/issues/669)
and [index #4](https://github.com/atto-lang/atto-index.rs/issues/4). Do not change
the closed facts-v1 kind decoder. Negotiate a versioned sidecar or a future
facts schema after the checked-IR identity and dependency contracts land.

## Typed allocation and retention graph

Use checked HIR/MIR/SSA, never lexical guesses. Each allocation-site identity
is qualified by unit, resolved callable, checked site, and context. Kind:
class, struct, closure environment, or mutable capture cell. A captureless
function value need not have an allocation node. An abstract allocation site
may denote multiple runtime instances. Include may-alias edges from containing
objects to retained referents, field stores and projections, nested aggregate
references, closure captures (including receiver and shared mutable cells).
Pure scalar/by-value copies without retained aliases are not retention edges.
Resolve loads, stores, phi nodes, loops, calls, receiver dispatch and captures
conservatively; unknown targets cannot imply nonescape.

Boundary roots: return, longer-lived store, suspension, actor/task, foreign or
opaque, unknown, deferred cleanup. Deferred retention is distinct from suspension; a
synchronous defer may still extend storage to the cleanup region without requiring
heap placement. Returning a struct by value may copy its scalar fields but
still expose retained referents. Escape of a referent does not imply escape
of a container. Suspension means an activation-lifetime concern, not
necessarily an actor or thread escape. Actor send/foreign roots express exposure
only, never permission to send closures or actor heap pointers.

Compute the least fixed point of boundary bits along directed retention edges.
An incomplete graph adds Unknown to every allocation in its scope; missing
summaries must not be silently interpreted as empty. The reference implementation
uses bounded iterative propagation with no recursion; its result is relative
to the input graph, not evidence that a real compiler supplied every edge.
No path feasibility claim. A nonescaping candidate is not a placement proof.

## Compiler work and placement

Interprocedural parameter/receiver/result summaries must identify retained
aliases and returned aliases, distinguish copying and borrowing, and converge
over recursive SCCs; unavailable/opaque callees require conservative exposure.
Invalidate dependent callers when a consumed analysis summary changes. Include
exceptional exits, defer/drop, cancellation, await/select, hidden captures,
identity observations, dynamic dispatch, ownership operations and FFI. Never
promote a borrow past its referent's lifetime to make an escape legal.

Possible placement after separate target, ownership and lifetime validation:

- class: scalar replacement, stack/region storage, actor-local heap;
- struct: SSA/register, inline in its owner, stack/region, heap when needed;
- closure: static function reference, direct call, stack environment,
  continuation frame, owned heap environment;
- mutable capture cell: preserve alias identity across closures, use an owned
  or explicitly permitted shared cell when required.

Preserve address/identity observations, mutation independence, observable
destruction and exactly-once cleanup. Stack eligibility also needs bounded
size/alignment, pinning, lifetime containment and resource constraints. An
actor-local 32-bit heap handle must not become a raw cross-actor pointer.
Closures are not made Sendable by escape analysis. No optimization may weaken
borrow checking or rely on runtime compilation or guest tracing GC.

## Index admission and queries (not implemented)

Bind sidecar evidence to exact source bytes, compiler identity/tree, target,
options, checked IR digest, dependency summary fingerprints and fact snapshot.
Validate bounded allocation IDs, edges, roots, coverage and site ownership
before transactional replacement. On stale/missing/rejected evidence return
UNKNOWN; do not reuse prior successful facts. Keep compiler-reported placement
and independently checked placement obligations separate.

Proposed typed CLI/MCP queries:
- escape(target): allocation kind, boundary reasons, coverage, may-paths;
- captures(target): mode, lifetime, capture cell, aliases and retained values;
- allocation(target): chosen storage, optimization reason, target and evidence;
- escape-impact(target): affected callers/captures and summary invalidation.

Never label structural graph reachability as PROVEN feasible. Negative escape
claims require complete conservative exporter evidence and independent checking.
Bound query work and output; expose truncated results explicitly.

## Qualification

Host reference tests: returned closure retaining a class and nested struct,
reverse-direction negative, shared mutable capture cells and cycles, independent
boundary reasons, partial coverage, invalid inputs/limits, exhaustive 512
three-node directed graphs times eight root sets times six boundary types
(28,672 cases across seven boundary kinds) against a transitive-closure oracle.
Additionally 65,536 mixed return/deferred and complete/partial graph cases use
an independent bounded path-enumeration oracle, plus root budget refusal.
This reconciles the distinct deferred boundary and multi-mask regression from #124;
producer node-level incompleteness must map to PartialGraph globally.

Real compiler tests are still required on all profiles: direct/local versus
returned class and struct, captureless/local/returned closure, nested and
mutable captures, indirect calls and recursion, stores into long-lived state,
await/select and cancellation, error cleanup, unknown dispatch/FFI, forbidden
borrow and closure transport, identity-observed allocations, and optimized
versus disabled runtime-dependent guest executions. Measure guest heap
allocations/bytes and copy counts, not host allocation proxies. Realtime/HDL
require separately bounded storage proofs or unsupported diagnostics.
