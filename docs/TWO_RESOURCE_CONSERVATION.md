# Two-resource allocation identity conservation

Run `node formal/two_resource_conservation.mjs`. A slot can be reused after move or destruction; allocation identity is not the slot identity. This finite model has two owner slots, two shared loan slots, and three non-repeating allocation identities. Every allocated identity is live in exactly one owner slot or retired exactly once; no loan targets a retired allocation. Cleanup atomically ends loans and retires all owners, abstracting a nonthrowing cleanup sequence. It does not model observable destructor order or failure during cleanup.

A separate allocation-indexed ledger checks each transition of the slot-indexed implementation. 106 reachable states, 1,378 attempted transitions, 444 admitted transitions, 102 cleanup witnesses, 54 two-live-resource states, and 60 states with all three allocation identities issued and at least one live resource. Detected mutants: move while borrowed, omit retirement, leave a loan at cleanup.

This is bounded host-side reference evidence, not a proof of actual compiler provenance, arbitrary loops, heap reclamation, native code, concurrency, mutable borrowing or exceptional destructor behavior. The companion Rust allocation census counts actual typed allocation occurrences, but does not establish retirement.
