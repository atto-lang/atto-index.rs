import {verifyScalarCfg} from "./scalar_cfg_checker.mjs";
// Host-only bounded evaluator. A verified graph is not necessarily a correct
// lowering; compare this result with independent source and guest oracles.
export function evaluateScalarCfg(doc, fuel=10000) {
 verifyScalarCfg(doc);
 if(!Number.isInteger(fuel)||fuel<1||fuel>100000)throw Error("invalid fuel");
 const signatures=new Map(doc.functions.map(f=>[f.name,f]));
 const MIN=-(1n<<63n),MAX=(1n<<63n)-1n;
 const trap=reason=>{throw {scalarTrap:reason}};
 const checked=x=>{if(x<MIN||x>MAX)trap("overflow");return x};
 const tick=()=>{if(fuel--===0)trap("budget")};
 function call(name,args,depth){
  if(depth>=64)trap("budget");
  const fn=signatures.get(name),blocks=new Map(fn.blocks.map(b=>[b.id,b]));
  const values=new Map();let b=blocks.get(fn.entry),incoming=[];
  for(;;){
   tick();
   b.params.forEach((p,i)=>values.set(p.id,incoming[i]));
   for(const o of b.ops){
    tick();const l=values.get(o.left),r=values.get(o.right);let v;
    switch(o.op){
     case "Argument":v=args[Number(o.integer)];break;
     case "ConstantI64":v=BigInt(o.integer);break;
     case "ConstantBool":v=o.boolean;break;
     case "CheckedAdd":v=checked(l+r);break;
     case "CheckedSubtract":v=checked(l-r);break;
     case "CheckedMultiply":v=checked(l*r);break;
     case "CheckedDivide":if(r===0n)trap("division_by_zero");v=checked(l/r);break;
     case "EqualI64":case "EqualBool":v=l===r;break;
     case "NotEqualI64":case "NotEqualBool":case "XorBool":v=l!==r;break;
     case "LessThanI64":v=l<r;break;
     case "GreaterThanI64":v=l>r;break;
     case "LessThanOrEqualI64":v=l<=r;break;
     case "GreaterThanOrEqualI64":v=l>=r;break;
     case "BoolNot":v=!l;break;
     case "Call":v=call(o.target,o.args.map(x=>values.get(x)),depth+1);break;
     default:throw Error("unimplemented verified opcode");
    }
    values.set(o.id,v);
   }
   const t=b.term;
   if(t.op==="return")return values.get(t.value);
   const e=t.op==="jump"?t.edge:(values.get(t.condition)?t.yes:t.no);
   incoming=e.args.map(x=>values.get(x)); // simultaneous edge transfer
   b=blocks.get(e.target);
  }
 }
 try{return {outcome:"returned",value:call("main",[],0).toString()}}
 catch(e){if(e&&e.scalarTrap)return {outcome:e.scalarTrap==="budget"?"inconclusive":"trap",reason:e.scalarTrap};throw e}
}
