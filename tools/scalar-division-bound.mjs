// Diagnostic-only pipeline. Byte pins and structural validity are distinct
// from authenticated producer identity and semantic equivalence.
import {bindScalarCfgBytes} from './scalar-cfg-byte-binding.mjs';
import {deriveScalarDivisionCandidates} from './scalar-cfg-ssa-bridge.mjs';
export function deriveBoundDivisionCandidates(sourceBytes,cfgBytes,pins){
 const {doc,identity}=bindScalarCfgBytes(sourceBytes,cfgBytes,pins);
 const analysis=deriveScalarDivisionCandidates(doc,identity.unit,identity.source_sha256);
 return {...analysis,identity,producer_attested:false,check_elision_authorized:false};
}
