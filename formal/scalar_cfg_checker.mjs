// Independent checker for atto-index-scalar-cfg-v1, normal-flow scalar SSA only.
// Does not establish source/IR equivalence, exceptional edges or ownership.
export function verifyScalarCfg(doc) {
 const fail=m=>{throw Error(m)}, need=(p,m)=>{if(!p)fail(m)};
 const arr=(v,max)=>Array.isArray(v)&&v.length<=max;
 const type=t=>t==="int"||t==="bool";
 const name=s=>typeof s==="string"&&/^[A-Za-z_][A-Za-z0-9_]*(?![\s\S])/.test(s)&&s.length<=128;
 const id=n=>Number.isSafeInteger(n)&&!Object.is(n,-0)&&n>=0&&n<65536;
 const fields=(o,required,optional=[])=>{
  need(o&&typeof o==="object"&&!Array.isArray(o),"invalid object");
  need(required.every(k=>Object.hasOwn(o,k))&&Object.keys(o).every(k=>required.includes(k)||optional.includes(k)),"unexpected/missing field");
 };
 fields(doc,["schema","producer","unit","source_sha256","scope","functions"]);
 need(doc.schema==="atto-index-scalar-cfg-v1"&&doc.scope==="normal-flow-scalar-ssa","schema/scope");
 need(typeof doc.producer==="string"&&doc.producer.length>0&&doc.producer.length<=128,"producer");
 need(typeof doc.unit==="string"&&doc.unit.length>0&&!/[\u0000-\u001f\u007f-\u009f:\\]/u.test(doc.unit)&&Array.from(doc.unit).every(c=>{let n=c.codePointAt(0);return n<0xd800||n>0xdfff})&&doc.unit.split("/").every(p=>p&&p!=="."&&p!==".."),"unit");
 need(typeof doc.source_sha256==="string"&&/^[0-9a-f]{64}(?![\s\S])/.test(doc.source_sha256),"digest");
 need(arr(doc.functions,65)&&doc.functions.length>0,"function count");
 const signatures=new Map();
 let blocks=0,definitions=0,uses=0,edges=0;
 for(const f of doc.functions){
  fields(f,["name","ret","entry","params","blocks"]);
  need(name(f.name)&&!signatures.has(f.name)&&type(f.ret)&&arr(f.params,16)&&f.params.every(type),"signature");
  need(arr(f.blocks,128)&&f.blocks.length>0,"blocks");
  signatures.set(f.name,f);
 }
 need(signatures.has("main")&&signatures.get("main").ret==="int"&&!signatures.get("main").params.length,"main signature");
 const intOps=new Set(["CheckedAdd","CheckedSubtract","CheckedMultiply","CheckedDivide"]);
 const intCmp=new Set(["EqualI64","NotEqualI64","LessThanI64","GreaterThanI64","LessThanOrEqualI64","GreaterThanOrEqualI64"]);
 const boolOps=new Set(["EqualBool","NotEqualBool","XorBool"]);
 for(const f of doc.functions){
  const map=new Map(),defs=new Map(),adj=new Map();
  const define=(v,b,pos)=>{
   need(id(v.id)&&type(v.type)&&!defs.has(v.id),"duplicate/invalid SSA definition");
   defs.set(v.id,{b,pos,type:v.type});
   need(defs.size<=65536,"definition budget");definitions++;
  };
  for(const b of f.blocks){
   fields(b,["id","params","ops","term"]);
   need(name(b.id)&&!map.has(b.id)&&arr(b.params,65536)&&arr(b.ops,65536),"block identity/budget");
   map.set(b.id,b);adj.set(b.id,[]);blocks++;
   b.params.forEach(v=>{fields(v,["id","type"]);define(v,b.id,-1);});
   b.ops.forEach((o,i)=>define(o,b.id,i));
  }
  need(map.has(f.entry)&&map.get(f.entry).params.length===0,"entry");
  for(let i=0;i<defs.size;i++)need(defs.has(i),"dense SSA IDs");
  const edgeList=t=>{
   if(t.op==="return"){fields(t,["op","value"]);return [];}
   if(t.op==="jump"){fields(t,["op","edge"]);return [t.edge];}
   if(t.op==="branch"){fields(t,["op","condition","yes","no"]);return [t.yes,t.no];}
   fail("terminator");
  };
  for(const b of f.blocks)for(const e of edgeList(b.term)){
   fields(e,["target","args"]);need(map.has(e.target)&&arr(e.args,65536)&&e.args.length===map.get(e.target).params.length,"edge target/arity");
   adj.get(b.id).push(e.target);edges++;
  }
  function reachable(omit){
   const seen=new Set(),todo=f.entry===omit?[]:[f.entry];
   for(let i=0;i<todo.length;i++){
    const b=todo[i];if(seen.has(b))continue;seen.add(b);
    for(const x of adj.get(b))if(x!==omit&&!seen.has(x))todo.push(x);
   }
   return seen;
  }
  need(reachable(null).size===map.size,"unreachable block");
  // A definition in D dominates B exactly when B cannot be reached from
  // entry in the graph with D removed. This is independent of the compiler's
  // iterative dominator-set algorithm.
  const avoiding=new Map([...map.keys()].map(d=>[d,reachable(d)]));
  const use=(v,b,pos,want)=>{
   need(id(v)&&defs.has(v),"missing SSA use");
   const d=defs.get(v);
   need(d.type===want,"SSA operand type");
   need(d.b===b?d.pos<pos:!avoiding.get(d.b).has(b),"SSA dominance/order");uses++;
  };
  const args=(a,types,b,pos)=>{
   need(arr(a,65536)&&a.length===types.length,"argument arity");
   a.forEach((v,i)=>use(v,b,pos,types[i]));
  };
  for(const b of f.blocks){
   b.ops.forEach((o,i)=>{
    const k=o.op,base=["id","type","op"];
    if(k==="ConstantI64"||k==="Argument"){
     fields(o,[...base,"integer"]);
     need(typeof o.integer==="string"&&/^-?(0|[1-9][0-9]*)(?![\s\S])/.test(o.integer)&&o.integer.length<=20,"integer encoding");
     const n=BigInt(o.integer);
     if(k==="ConstantI64")need(o.type==="int"&&n>=-(1n<<63n)&&n<1n<<63n,"i64 range/type");
     else need(n>=0n&&n<BigInt(f.params.length)&&f.params[Number(n)]===o.type&&b.id===f.entry,"argument signature");
    }else if(k==="ConstantBool"){fields(o,[...base,"boolean"]);need(o.type==="bool"&&typeof o.boolean==="boolean","bool constant");}
    else if(intOps.has(k)||intCmp.has(k)||boolOps.has(k)){
     fields(o,[...base,"left","right"]);const operand=boolOps.has(k)?"bool":"int";
     need(o.type===(intOps.has(k)?"int":"bool"),"binary result type");
     use(o.left,b.id,i,operand);use(o.right,b.id,i,operand);
    }else if(k==="BoolNot"){fields(o,[...base,"left"]);need(o.type==="bool","not type");use(o.left,b.id,i,"bool");}
    else if(k==="Call"){
     fields(o,[...base,"target","args"]);const target=signatures.get(o.target);
     need(target&&target.ret===o.type,"call signature");args(o.args,target.params,b.id,i);
    }else fail("unsupported opcode");
   });
   const t=b.term,pos=b.ops.length;
   if(t.op==="return")use(t.value,b.id,pos,f.ret);
   if(t.op==="branch")use(t.condition,b.id,pos,"bool");
   for(const e of edgeList(t))args(e.args,map.get(e.target).params.map(p=>p.type),b.id,pos);
  }
 }
 return {functions:doc.functions.length,blocks,definitions,uses,edges,scope:doc.scope};
}
