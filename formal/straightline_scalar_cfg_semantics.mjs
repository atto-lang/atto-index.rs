// Host-only bounded semantic reference, not source/IR equivalence or guest execution.
export function evaluateStraightLine(doc, stepLimit=4096) {
  // Reference interpreter for closed, acyclic, single-block signed i64 CFGs.
  // Caller must independently verify source identity and full structural schema.
  const need=(ok,msg)=>{if(!ok)throw Error(msg)};
  const min=-(1n<<63n), max=(1n<<63n)-1n;
  const trap=reason=>({status:"trap",reason});
  let steps=0;
  need(Number.isSafeInteger(stepLimit)&&stepLimit>0&&stepLimit<=65536,"invalid budget");
  need(doc.schema==="atto-index-scalar-cfg-v1"&&doc.scope==="normal-flow-scalar-ssa","scope");
  const funcs=new Map();
  for(const f of doc.functions){
    need(!funcs.has(f.name)&&f.ret==="int"&&f.params.every(t=>t==="int"),"unsupported signature");
    need(f.blocks.length===1&&f.blocks[0].id===f.entry&&f.blocks[0].params.length===0,"unsupported CFG");
    funcs.set(f.name,f);
  }
  need(funcs.has("main")&&funcs.get("main").params.length===0,"main signature");
  const active=new Set();
  function call(name,args){
    const f=funcs.get(name);
    need(f&&args.length===f.params.length&&!active.has(name)&&active.size<64,"unsupported call");
    active.add(name);
    try{
      const env=new Map(), b=f.blocks[0];
      const read=id=>{need(env.has(id),"undefined operand");return env.get(id)};
      for(const op of b.ops){
        need(++steps<=stepLimit,"step budget");
        need(op.type==="int"&&Number.isSafeInteger(op.id)&&op.id>=0&&!env.has(op.id),"invalid definition");
        let v;
        if(op.op==="ConstantI64"){
          need(typeof op.integer==="string"&&/^(0|-?[1-9][0-9]*)$/.test(op.integer)&&op.integer.length<=20,"integer encoding");
          v=BigInt(op.integer);need(v>=min&&v<=max,"invalid constant");
        } else if(op.op==="Argument"){
          need(typeof op.integer==="string"&&/^(0|[1-9][0-9]*)$/.test(op.integer)&&op.integer.length<=5,"argument index");
          const i=Number(op.integer);need(i<args.length,"argument index");v=args[i];
        } else if(op.op==="Call"){
          const result=call(op.target,op.args.map(read));
          if(result.status==="trap")return result;
          v=result.value;
        } else {
          const a=read(op.left), b=read(op.right);
          switch(op.op){
            case "CheckedAdd":v=a+b;break;
            case "CheckedSubtract":v=a-b;break;
            case "CheckedMultiply":v=a*b;break;
            case "CheckedDivide":
              if(b===0n)return trap("divide-by-zero");
              v=a/b;break;
            default:throw Error("unsupported opcode");
          }
          if(v<min||v>max)return trap("overflow");
        }
        env.set(op.id,v);
      }
      need(b.term.op==="return","unsupported terminator");
      return {status:"ok",value:read(b.term.value)};
    } finally {active.delete(name)}
  }
  const result=call("main",[]);
  return result.status==="ok"?{status:"ok",value:result.value.toString()}:result;
}
function selftest(evaluate) {
  const need=(p,m)=>{if(!p)throw Error(m)};
  const fn=(name,params,ops,value)=>({name,ret:"int",params,entry:"entry",blocks:[{id:"entry",params:[],ops,term:{op:"return",value}}]});
  const constant=(id,n)=>({id,type:"int",op:"ConstantI64",integer:String(n)});
  const arg=(id,n)=>({id,type:"int",op:"Argument",integer:String(n)});
  const bin=(id,op,left,right)=>({id,type:"int",op,left,right});
  const call=(id,target,args)=>({id,type:"int",op:"Call",target,args});
  const doc=functions=>({schema:"atto-index-scalar-cfg-v1",scope:"normal-flow-scalar-ssa",functions});
  let small=0,boundary=0,mutants=0,denials=0;
  const ops=["CheckedAdd","CheckedSubtract","CheckedMultiply","CheckedDivide"];
  for(let a=-32;a<32;a++)for(let b=-32;b<32;b++)for(const op of ops){
    const result=evaluate(doc([fn("main",[],[constant(0,a),constant(1,b),bin(2,op,0,1)],2)]));
    if(op==="CheckedDivide"&&b===0)need(result.status==="trap"&&result.reason==="divide-by-zero","zero divisor");
    else {
      const expected=op==="CheckedAdd"?a+b:op==="CheckedSubtract"?a-b:op==="CheckedMultiply"?a*b:Math.trunc(a/b);
      need(result.status==="ok"&&result.value===String(expected),"small arithmetic oracle");
    }
    small++;
  }
  const min=-(1n<<63n),max=(1n<<63n)-1n;
  for(const [a,b,op,expected] of [[max,1n,"CheckedAdd","overflow"],[min,1n,"CheckedSubtract","overflow"],[min,-1n,"CheckedMultiply","overflow"],[min,-1n,"CheckedDivide","overflow"],[max,0n,"CheckedDivide","divide-by-zero"],[min,1n,"CheckedDivide",String(min)],[max,0n,"CheckedAdd",String(max)],[min,0n,"CheckedMultiply","0"],[-7n,3n,"CheckedDivide","-2"],[7n,-3n,"CheckedDivide","-2"]]){
    const r=evaluate(doc([fn("main",[],[constant(0,a),constant(1,b),bin(2,op,0,1)],2)]));
    need(expected==="overflow"||expected==="divide-by-zero"?r.status==="trap"&&r.reason===expected:r.status==="ok"&&r.value===expected,"boundary oracle");boundary++;
  }
  const choose=fn("choose",["int","int"],[arg(0,0),arg(1,1),bin(2,"CheckedSubtract",0,1)],2);
  const main=fn("main",[],[constant(0,42),constant(1,21),call(2,"choose",[0,1])],2);
  need(evaluate(doc([choose,main])).value==="21","ordered args");
  const swapped=fn("main",[],[constant(0,42),constant(1,21),call(2,"choose",[1,0])],2);
  need(evaluate(doc([choose,swapped])).value==="-21","argument swap not detected");mutants++;
  const flipped=fn("choose",["int","int"],[arg(0,0),arg(1,1),bin(2,"CheckedSubtract",1,0)],2);
  need(evaluate(doc([flipped,main])).value==="-21","operand swap not detected");mutants++;
  const recur=fn("main",[],[call(0,"main",[])],0);
  const malformed=fn("main",[],[constant(0,1),bin(1,"CheckedAdd",0,99)],1);
  for(const thunk of [()=>evaluate(doc([recur])),()=>evaluate(doc([malformed])),()=>evaluate(doc([choose,main]),1)]){
    let denied=false;try{thunk()}catch{denied=true}need(denied,"invalid graph or exhausted budget admitted");denials++;
  }
  return {small,boundary,mutants,denials};
}
console.log(JSON.stringify(selftest(evaluateStraightLine)));
