# Diagnostic queries

Run `atto-index update ROOT` with a facts-v1 producer. The first refresh with
the new profile rebuilds the old workspace so that prior rejections can be
indexed. Directly ingested legacy databases require a fresh rebuild.
A query reads one committed generation, which may differ from the filesystem.

```sh
atto-index errors-at .atto/index/static.sqlite src/main.atto 42
atto-index error .atto/index/static.sqlite E_UNSUPPORTED_BLAH
atto-index diagnostics .atto/index/static.sqlite request.json
```

The last command shares its request with MCP `atto_index_diagnostics`.

```json
{"code":"E_A","package":"org.example.pay","namespace":"worker","transitive":true,"limit":20}
```

Use either code or unit and positive line. Package and namespace filters
are exact. Omit both to search across the workspace. Supply the returned
generation and next_offset as generation and offset to continue. Restart
on stale generation. Pages default to 50 and allow 1–100 results.
Queries have a statement budget and 256 KiB output cap.

## Evidence

Rust v1 rejection headers and function rejections supply observed codes.
A matching header and declaration collapse to the declaration. Java's
position-free E_JAVA_CHECK header appears with a null line on reverse lookup.
No message text is copied to responses. Missing positions never match a
positive line. An absent scope is returned as empty strings.

An optional function member named `diagnostic_index_v1` can provide potential
diagnostics in the existing compiler fact stream. Example member value

```json
{"package":"org.example.pay","namespace":"worker","fingerprints":{},
 "sites":[{"line":42,"col":9,"code":"E_A","relation":"may_trigger"}]}
```

Emit a member with empty sites for callers that have no direct diagnostic.
Use compiler-resolved identities. Closed-unit producers without a resolver omit
both package and namespace. A single missing field is invalid. These are producer claims with no registry
attestation. Positions are positive and within the declared function lines.
Omitted column means unknown. The index admits up to 4,096 sites per function
and 100,000 member and site inputs per unit, counting duplicate sites.
An over-budget update rolls back the transaction. Relations are defines, emits, may_trigger,
propagates, handles, translates and tests. Optional fingerprint entries
interface, implementation, ownership, effects and lookup are lowercase
SHA-256 digests. The index computes the source and site-set digests.
Accepted-to-accepted refreshes with diagnostic members keep the unit ID and
apply set differences to potential sites. Unchanged edges receive no writes.
Membership receipts and other unit projections refresh at file granularity.
Rejections, full loss of the extension and removals use cascading deletion.
The historical candidate API is separate and cannot supply current results.

Transitive queries traverse exact ordinary call edges within each unit.
Recursive UNION deduplicates cycles. Only emits, may_trigger and propagates
seed traversal. A candidate_call can have a handler on the path. Results
are partial and cannot certify propagation, recovery, parity or error absence.

## Refresh limits

The update report's diagnostic_impact compares qualified declarations in
replaced and removed files, including old and new scopes of moves. Missing
dimensions count as unknown. Prior consumers come from a current validated
dependency manifest and are conservative across dimensions. The report
limits output to 128 scopes and 128 consumers. It never licenses skipping
a compilation. Source files remain the replacement boundary. Linked import
resolution, producer emission of the optional field across backends, and
editor integration remain separate work.

## Checked arithmetic example

The Rust producer pilot assigns the candidate code `E_INT_OVERFLOW` to
checked signed integer addition, subtraction and multiplication. This is a
potential runtime trap, distinct from an observed compiler rejection such as
`E_CONST_OVERFLOW`. The expression start may be an opening parenthesis.
Constant ranges and path reachability are not proven here.

The integration fixture `tests/fixtures/checked_overflow.jsonl` comes from
the Rust parser and checker with a test version label. Two expressions in
`scale` yield two sites on line 2. An exact call from `main` yields one
candidate at line 4 only when transitive lookup is requested.

## Manifest entry scopes

Run `atto-index update ROOT --package-scopes --attoc PATH` with a compiler
supporting `attoc --index-scopes MANIFEST OUT`. Keep the option enabled
on subsequent updates. An ordinary update removes these optional labels.
The index stages bounded regular .atto.pkg.toml files under the workspace,
checks the compiler's digest against each snapshot and rechecks the inputs
before publication. The compiler emits a tab-separated atto-index-scopes-v1
header with manifest SHA-256 and package@version, followed by namespace
and entry path pairs. The compiler's local package parser determines validity.

Only explicitly exported entry files receive labels. No directory inference
or linked dependency resolution is performed. A nearer package boundary
prevents an outer package claiming that entry. Duplicate package identities,
missing entries and symlink manifests fail the update. Declaration scopes
from the compiler take precedence over entry labels. Manifest-only changes
update the affected labels and advance the database generation without
recompiling unchanged units. Fact receipts continue to identify compiler
facts. Pin the query generation to include the current labels.

Example request for an exported entry containing an actor

```json
{"code":"E_HEAP_EXHAUSTED","package":"org.demo.db@1.2.3","namespace":"worker","actor":"Worker"}
```

The actor filter uses the recorded function owner and applies to returned
sites, including candidate callers. It does not traverse actor messages.
The Rust Wasm producer also records checked integer negation as
E_INT_OVERFLOW, and string concatenation and checked class construction
as possible E_HEAP_EXHAUSTED sites. These codes denote candidates only.

Run `cargo test --locked --release --test diagnostic_live scoped_lookup -- --nocapture`
to sample the in-memory MCP query against 10,000 synthetic exported units.
The benchmark checks each result and reports median and p95 for 31 lookups.
Timing excludes setup, compilation, filesystem I/O and transport overhead.

### Manifest cache and update explanations

Scoped updates still read manifest bytes and check the source inventory.
A matching workspace, compiler binary and revision, protocol version,
package directory and manifest digest allow reuse of a stored resolver
response. The index checks its receipt, decodes the response again and
revalidates ownership against the current package boundaries. A cache
receipt detects accidental damage and does not attest a publisher.
Use `--force` to rerun every resolver. Unscoped updates prune the cache.

The report counts `manifest_cache_hits`, `manifests_resolved` and
`diagnostic_impact.manifest_cache_writes`. Cache repairs alone do not
advance the semantic generation. Changed units carry a reason such as
`new_unit`, `source_changed`, `workspace_or_compiler_changed`,
`unit_compiler_changed` or `forced`. The compiler identity probe still
runs once per refresh.

### Declaration and caller changes

On a changed generation, `diagnostic_impact.contract_delta` separates
observed changes to declaration fingerprints from the conservative scope
report. It compares available fields except the whole-file source digest,
including fields newly supplied or withdrawn. A move appears under both
scopes. The Rust guest pilot supplies a scalar signature fingerprint for
simple top-level functions, and a separate fingerprint for declared effects,
suspension, purity, generator mode and inferred escaping throw/raise bits.
These are projections of the checked contract, not ABI or safety receipts.

`changed_callers` identifies additions, removals, relocations and retargeting
of recorded exact ordinary calls. `upstream_callers` follows the union of
the prior and replacement graphs with a visited set. These candidates can
overestimate propagation. A removed call may still have prior callers.
Each graph is bounded at 65,536 call records and each result list at 128
entries. Truncation or missing evidence never permits compiler reuse.

E_STACK_EXHAUSTED is a potential guest trap at a resolved call that the
Wasm backend guards against recursive depth exhaustion. An ordinary call
into the cycle is at most a transitive candidate for this code.

### Target one package or namespace

```sh
atto-index update . --only-package org.demo.db@1.2.3 --only-namespace worker
atto-index update . --only-package org.demo.db@1.2.3
```

Use the returned `database` path for `errors-at`, `error`, `diagnostics` or
the MCP server. Each selector owns a separate SQLite database under
`.atto/index/selections/`. The default workspace index stays untouched.
The command rejects a manual `--db` override. The JSON result reports
`workspace_complete: false`, the exact selection, filenames scanned,
`source_units_checked`, compiled units and removed entries.

The package selector includes every explicit manifest namespace entry
in the exact resolved package version. The namespace selector uses exact
equality. An unknown target fails on first use. If an existing target
disappears from the resolved map, refresh removes its old facts.
Malformed manifests, missing declared files and compiler transport errors
abort publication. A semantic rejection replaces the previous unit with
its diagnostic evidence.

The index still enumerates workspace paths and checks manifest ownership
before and after compilation. Only selected entry sources are read for
hashing and compilation. An unchanged refresh still runs the compiler
identity probe. The selector applies to closed-unit indexing. It does
not split declarations inside a shared source file or authorize reuse of
linked imports. A package view excludes unexported files. Run the regular
`update --package-scopes` for a complete source inventory.

To compare a real compiler with the index CLI, run
`node tests/selected_entries.mjs /path/to/atto-index /path/to/attoc`.
The test uses temporary files and checks cold and warm refreshes, unrelated
invalid UTF-8, one edited entry, entry moves, loss of the selected namespace,
and the matching locations from a forced workspace rebuild.

### Editor queries and affected namespaces

A line query may include `source_sha256`, the lower-case SHA-256 digest
of the exact UTF-8 document bytes. The query fails if the stored source
is missing or differs, even for an empty page. On success, Rust sites
with valid scalar columns return a zero-based `utf16_position` point
for editor navigation. Missing or unsupported coordinates give null.
This is a point, with no inferred range or fix. Continue to pin the
generation when paging. Reverse code lookups can span documents and
therefore reject a single document pin.

`diagnostic_impact.contract_delta.affected_scopes` groups changed contracts,
rewired calls and their exact upstream callers by package and namespace
across the old and new snapshots. Moves include both owners. Results
are sorted and capped at 128 scopes. Check `affected_scope_count`,
`truncated` and `unresolved_scope`. These describe available evidence
within the refreshed units. The closed-unit profile cannot establish
that a linked consumer in another package can be reused.
