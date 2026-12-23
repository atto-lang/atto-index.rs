// Independent finite oracle for the declared source-bound parity profile.
// It does not import Rust code, run a compiler or qualify a backend.
import {readFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
function reference(corpus,hash) {
  const check=(cond,msg)=>{if(!cond)throw Error(msg)};
  const drop=new Set(["line","col","end_line","text","compiler","compiler_version","compiler_git_sha","precision","lines","diagnostic"]);
  const sorted=x=>Array.isArray(x)?x.map(sorted):x&&typeof x==="object"?Object.fromEntries(Object.keys(x).sort().map(k=>[k,sorted(x[k])])):x;
  function projection(records) {
    let [h,...body]=records;
    let header={kind:"unit",unit:h.unit,source_sha256:h.source_sha256,outcome:h.outcome};
    return [header,...body.map(v=>Object.fromEntries(Object.entries(v).filter(([k])=>!drop.has(k)).map(([k,x])=>[k,k==="rejected"&&x!==null?true:x])))].map(v=>JSON.stringify(sorted(v))).sort().join("\n");
  }
  function admissible(l,r,digest) {
    let names=[l[0].compiler,r[0].compiler];
    if(new Set(names).size!==2||names.some(n=>typeof n!=="string"||!n||/[\s\u0000-\u001f\u007f-\u009f]/u.test(n)))return false;
    for(const records of [l,r]){
      let [h,...body]=records;
      if(h.source_sha256!==digest||h.outcome!=="accepted"||h.diagnostic!=null||typeof h.compiler_version!=="string"||!h.compiler_version.trim())return false;
      let fn=body.filter(x=>x.kind==="function");
      if(!fn.length||fn.some(x=>x.coverage!=="full"||!Array.isArray(x.gaps)||x.gaps.length!==0||x.rejected!==null))return false;
    }
    return projection(l)===projection(r);
  }
  let matched=0, mutations=0, metamorphic=0;
  for(const {name,source,left,right} of corpus){
    const l=left.trim().split("\n").map(JSON.parse),r=right.trim().split("\n").map(JSON.parse),digest=hash(source);
    check(l[0].source_sha256===digest&&r[0].source_sha256===digest,`${name}: source digest`);
    check(admissible(l,r,digest)&&admissible(r,l,digest),`${name}: baseline`);
    matched+=l.length;
    const copy=x=>JSON.parse(JSON.stringify(x));
    let shifted=copy(r);for(const v of shifted.slice(1))v.line+=123;
    check(admissible(l,shifted,digest),`${name}: position invariance`);
    let duplicate=copy(r);duplicate.push(copy(duplicate.find(x=>x.kind==="ref")||duplicate[1]));
    check(!admissible(l,duplicate,digest),`${name}: multiset multiplicity`);
    metamorphic+=2;
    for(let mask=0;mask<256;mask++){
      let a=copy(l),b=copy(r);
      if(mask&1)b[0].compiler=a[0].compiler+" ";
      if(mask&2)a[0].compiler_version=" ";
      if(mask&4)for(const x of [a,b])x[0].outcome="rejected";
      if(mask&8)for(const x of [a,b])for(const f of x.filter(v=>v.kind==="function"))f.gaps=["unmodeled"];
      if(mask&16)for(const x of [a,b])for(const f of x.filter(v=>v.kind==="function"))delete f.rejected;
      if(mask&32)for(const x of [a,b])x[0].diagnostic="producer rejected body";
      if(mask&64){let f=b.find(v=>v.kind==="function");f.ret=f.ret==="bool"?"int":"bool";}
      let d=mask&128?hash("wrong source"):digest;
      check(admissible(a,b,d)===(mask===0),`${name}: mask ${mask}`);
      mutations++;
    }
  }
  return {fixture_pairs:corpus.length,matching_records:matched,mutation_combinations:mutations,metamorphic_checks:metamorphic,scope:"independent finite reference model; not Rust execution or compiler qualification"};
}
const cases = ["bools","chain","nested","pay","reassign"];
const corpus = cases.map(name => ({
  name,
  source: readFileSync(new URL('../tests/parity/'+name+'.atto',import.meta.url),'utf8'),
  left: readFileSync(new URL('../tests/parity/'+name+'.rs.jsonl',import.meta.url),'utf8'),
  right: readFileSync(new URL('../tests/parity/'+name+'.java.jsonl',import.meta.url),'utf8')
}));
const digest = source => createHash('sha256').update(source,'utf8').digest('hex');
console.log(JSON.stringify(reference(corpus,digest)));
