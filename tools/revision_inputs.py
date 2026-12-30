#!/usr/bin/env python3
"""Conservative, source-bound input identities. Not semantic fingerprints."""
from interface_projection import canonical, project, require, sha, SHA, text


def bind(facts, source, *, unit, producer, version, facts_pin, source_pin,
         toolchain_pin, config_pin, backend, target):
    for pin in (facts_pin, source_pin, toolchain_pin, config_pin):
        require(isinstance(pin, str) and SHA.fullmatch(pin), 'invalid input digest')
    require(sha(source) == source_pin, 'source pin mismatch')
    require(all(text(x) and len(x.encode('utf-8')) <= 256 for x in (backend, target)),
            'invalid backend or target')
    interface = project(facts, source, unit, producer, version, facts_pin)
    # Entire unit, not a per-function body hash. Even comments invalidate it.
    implementation = sha(canonical(['atto-unit-source-input-v1', unit, source_pin]))
    analysis = sha(canonical(['atto-unit-analysis-input-v1', implementation,
                              producer, version, facts_pin, toolchain_pin,
                              config_pin, backend, target]))
    return dict(schema='atto-unit-input-receipt-v1', unit=unit, source_sha256=source_pin,
                facts_sha256=facts_pin, producer=producer, version=version,
                toolchain_sha256=toolchain_pin, config_sha256=config_pin,
                backend=backend, target=target, interfaces=interface['signatures'],
                implementation_input_sha256=implementation, analysis_input_sha256=analysis,
                implementation_complete=False, analysis_complete=False,
                manifest_eligible=False, can_reuse_analysis=False, can_skip_tests=False,
                merge_eligible=False)
