import {futureUse} from "./resource_future_use.mjs";
import {planEarlyDrop} from "./resource_early_drop_candidate.mjs";
// Conditional candidate only. External effect/observation evidence is not authenticated.
export function planCheckedEarlyDrop(g,b,facts){
 const analysis=futureUse(g);
 if(analysis.verdict!=="accept")return {verdict:"reject",reason:"invalid_original"};
 if(!facts||!Array.isArray(facts.resources))return {verdict:"unchanged",reason:"missing_external_evidence"};
 const safe=new Set(analysis.rows.filter(r=>r.block===b&&!r.mayUseAfter).map(r=>r.resource));
 const eligible=facts.resources.filter(r=>safe.has(r));
 if(!eligible.length)return {verdict:"unchanged",reason:"no_verified_drop_only_resource"};
 // Do not silently discard invalid or duplicate evidence.
 if(new Set(facts.resources).size!==facts.resources.length||facts.resources.some(r=>typeof r!=="string"||!g.resources.includes(r)))return {verdict:"unchanged",reason:"invalid_resource_evidence"};
 return planEarlyDrop(g,b,{...facts,resources:eligible});
}
