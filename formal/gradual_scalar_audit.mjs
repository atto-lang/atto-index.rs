// Independent host BigInt oracle. Structural CFG validation is not source authentication.
import {verifyScalarCfg} from './scalar_cfg_checker.mjs';
function auditVerifiedScalarCfg(doc, selected, verify) {
 const MIN=-(1n<<63n), MAX=(1n<<63n)-1n, full=()=>[MIN,MAX];
 const fail=m=>{throw Error(m)}, min=(a,b)=>a<b?a:b,max=(a,b)=>a>b?a:b;
 if(!doc||!Array.isArray(doc.functions)||doc.functions.length>65)fail("function budget");
 let blockCount=0,defCount=0;
 for(const f of doc.functions){
   if(!f||!Array.isArray(f.blocks))fail("blocks");
   blockCount+=f.blocks.length;if(blockCount>128)fail("block budget");
   for(const b of f.blocks){
     if(!b||!Array.isArray(b.ops)||!Array.isArray(b.params))fail("definitions");
     defCount+=b.ops.length+b.params.length;if(defCount>4096)fail("definition budget");
   }
 }
 verify(doc);
 if(typeof selected!=="string")fail("selector");
 const f=doc.functions.find(x=>x.name===selected);if(!f)fail("selector");
 const unsupported=reason=>({coverage:"unsupported",reason,obligations:[]});
 if(f.blocks.some(b=>b.params.length||b.term.op==="jump"))return unsupported("loop_or_phi_or_missing_terminator");
 if(f.blocks.some(b=>b.ops.some(o=>o.op==="Call")))return unsupported("opaque_call");
 const blocks=new Map(f.blocks.map(b=>[b.id,b])), visited=new Set(), rows=[];
 const pending=[[f.entry,new Map(),new Map()]];
 const complement={LessThanI64:"GreaterThanOrEqualI64",LessThanOrEqualI64:"GreaterThanI64",GreaterThanI64:"LessThanOrEqualI64",GreaterThanOrEqualI64:"LessThanI64",EqualI64:"NotEqualI64",NotEqualI64:"EqualI64"};
 while(pending.length){
   const [id,ranges,cmp]=pending.pop(), b=blocks.get(id);
   if(visited.has(id))return unsupported("join_or_cycle");
   visited.add(id);
   for(const o of b.ops){
     if(o.op==="ConstantI64"){const n=BigInt(o.integer);ranges.set(o.id,[n,n]);continue}
     if(o.op==="Argument"&&o.type==="int"){ranges.set(o.id,full());continue}
     if(Object.hasOwn(complement,o.op)){cmp.set(o.id,o);continue}
     if(o.type==="bool")continue;
     const a=ranges.get(o.left),c=ranges.get(o.right);
     if(!a||!c)fail("missing verified integer fact");
     let lo=MIN,hi=MAX,safe=false;
     switch(o.op){
       case "CheckedAdd":lo=a[0]+c[0];hi=a[1]+c[1];safe=lo>=MIN&&hi<=MAX;break;
       case "CheckedSubtract":lo=a[0]-c[1];hi=a[1]-c[0];safe=lo>=MIN&&hi<=MAX;break;
       case "CheckedMultiply":{
         const p=[a[0]*c[0],a[0]*c[1],a[1]*c[0],a[1]*c[1]];
         lo=p.reduce(min);hi=p.reduce(max);safe=lo>=MIN&&hi<=MAX;break}
       case "CheckedDivide":safe=(c[0]>0n||c[1]<0n)&&!(a[0]===MIN&&c[0]<=-1n&&c[1]>=-1n);break;
       default:return unsupported("unsupported_opcode");
     }
     ranges.set(o.id,safe?[lo,hi]:full());
     rows.push({block:id,value:o.id,op:o.op,left:o.left,right:o.right,result:safe?"model_safe":"unknown",disposition:"no_change_requested"});
   }
   if(b.term.op==="return")continue;
   if(b.term.yes.target===b.term.no.target)return unsupported("duplicate_edge");
   for(const [taken,edge] of [[false,b.term.no],[true,b.term.yes]]){
     const next=new Map(ranges),test=cmp.get(b.term.condition);
     if(test){
       const a=ranges.get(test.left),c=ranges.get(test.right);
       if(!a||!c)fail("missing comparison fact");
       const reverse={LessThanI64:"GreaterThanI64",LessThanOrEqualI64:"GreaterThanOrEqualI64",GreaterThanI64:"LessThanI64",GreaterThanOrEqualI64:"LessThanOrEqualI64",EqualI64:"EqualI64",NotEqualI64:"NotEqualI64"};
       const refine=(left,right,op)=>{
         const [rlo,rhi]=next.get(right);
         if(rlo!==rhi)return true;
         const k=rlo;let [lo,hi]=next.get(left);
         switch(op){
          case "LessThanI64":hi=min(hi,k-1n);break;
          case "LessThanOrEqualI64":hi=min(hi,k);break;
          case "GreaterThanI64":lo=max(lo,k+1n);break;
          case "GreaterThanOrEqualI64":lo=max(lo,k);break;
          case "EqualI64":lo=max(lo,k);hi=min(hi,k);break;
          case "NotEqualI64":if(lo===k)lo++;else if(hi===k)hi--;break;
         }
         if(lo>hi)return false;
         next.set(left,[lo,hi]);return true;
       };
       const op=taken?test.op:complement[test.op];
       if(!refine(test.left,test.right,op)||!refine(test.right,test.left,reverse[op]))
         return unsupported("unvalidated_contradiction");
     }
     pending.push([edge.target,next,new Map(cmp)]);
   }
 }
 if(visited.size!==blocks.size)return unsupported("incomplete_traversal");
 rows.sort((a,b)=>a.value-b.value);
 return {coverage:"scalar_arithmetic_model_only",obligations:rows};
}
export function auditScalarCfg(doc, selected) { return auditVerifiedScalarCfg(doc, selected, verifyScalarCfg); }

/** Compare two models on the same immutable CFG, never certify either.
 * Identity digests are computed by the caller over the supplied physical bytes.
 */
export function compareRustAudit(doc, selected, report, identities) {
 const need=(p,m)=>{if(!p)throw Error(m)};
 const fields=(o,keys)=>o&&typeof o==="object"&&!Array.isArray(o)&&
   Object.keys(o).length===keys.length&&keys.every(k=>Object.hasOwn(o,k));
 const hex=x=>typeof x==="string"&&/^[0-9a-f]{64}$/.test(x);
 need(doc?.producer==="atto-source.rs","Rust CFG producer required");
 need(fields(identities,["source","cfg","guest"])&&Object.values(identities).every(hex),"digest identities");
 need(fields(report,["schema","producer","unit","source_sha256","cfg_sha256","guest_sha256","callable","policy","evidence","analysis"]),"report fields");
 need(report.schema==="atto-gradual-scalar-audit-v1"&&report.producer===doc.producer&&
   report.unit===doc.unit&&report.callable===selected&&report.policy==="audit_only"&&
   report.evidence==="model_only","report scope/policy");
 need(report.source_sha256===identities.source&&doc.source_sha256===identities.source&&
   report.cfg_sha256===identities.cfg&&report.guest_sha256===identities.guest,"report identity mismatch");
 const expected=auditScalarCfg(doc,selected), got=report.analysis;
 const unsupported=expected.coverage==="unsupported";
 need(fields(got,unsupported?["coverage","reason","obligations"]:["coverage","obligations"]),"analysis fields");
 need(got.coverage===expected.coverage&&(!unsupported||got.reason===expected.reason),"coverage disagreement");
 need(Array.isArray(got.obligations)&&got.obligations.length===expected.obligations.length,"obligation inventory mismatch");
 const keys=["block","value","op","left","right","result","disposition"];
 const byId=new Map(expected.obligations.map(row=>[row.value,row]));
 for(const row of got.obligations){
   need(fields(row,keys),"obligation fields");
   const model=byId.get(row.value);
   need(model&&keys.every(k=>Object.is(row[k],model[k])),"obligation disagreement");
   byId.delete(row.value);
 }
 need(byId.size===0,"missing obligation");
 return {status:"MODEL_AGREEMENT_ONLY",coverage:expected.coverage,obligations:expected.obligations.length,
   guest_execution:"NOT_ESTABLISHED_BY_COMPARISON",check_elision:false};
}
