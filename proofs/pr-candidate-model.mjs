// Independent finite model of candidate fingerprint preservation; not native Rust execution.
import assert from "node:assert/strict";
function classify(a,b,h,m){
  if(a!==b && a!==h && b!==h)return "overlap_requires_review";
  const expected=a===b?h:b;
  return m===expected?"declared_fingerprint_preserved":a===b&&a===h?"candidate_only_change":"expected_fingerprint_not_preserved";
}
const values=[null,"a","b","c"];
let cases=0,checks=0;
const mutations={prefer_head_on_overlap:0,ignore_candidate_only:0,resurrect_deleted:0,ignore_base_change:0};
const counts={};
function eq(a,b){assert.equal(a,b);checks++;}
for(const a of values)for(const b of values)for(const h of values)for(const m of values){
  cases++;
  // Independent set-of-branch-intents oracle; no precedence choice on divergence.
  const intents=new Set([b,h].filter(x=>x!==a));
  const allowed=intents.size===0?new Set([a]):intents;
  const actual=classify(a,b,h,m);
  const expected=intents.size===2?"overlap_requires_review":allowed.has(m)?"declared_fingerprint_preserved":intents.size===0?"candidate_only_change":"expected_fingerprint_not_preserved";
  eq(actual,expected);eq(classify(a,h,b,m),actual);
  eq(actual==="declared_fingerprint_preserved",intents.size<=1&&allowed.has(m));
  counts[actual]=(counts[actual]??0)+1;
  if(intents.size===2&&m===h)mutations.prefer_head_on_overlap++;
  if(intents.size===0&&m!==a)mutations.ignore_candidate_only++;
  if(a!==null&&allowed.size===1&&allowed.has(null)&&m===a)mutations.resurrect_deleted++;
  if(h===a&&b!==a&&m===a)mutations.ignore_base_change++;
}
for(const n of Object.values(mutations))eq(n>0,true);
console.log(JSON.stringify({cases,checks,counts,mutations}));
