import {checkResourceCfg} from "./resource_cfg_checker.mjs";
const alloc={op:"alloc",resource:"r",owner:"a"},drop={op:"drop",owner:"a"},move={op:"move",from:"a",to:"b"},back={op:"move",from:"b",to:"a"},borrow={op:"borrow",owner:"a",loan:"l",kind:"shared"},end={op:"end",loan:"l"},read={op:"read",owner:"a"};
const term=op=>({op}),go=target=>({op:"goto",target}),block=(id,ops,term)=>({id,ops,term});
const doc=blocks=>({schema:"atto-resource-cfg-reference-v1",resources:["r"],owners:["a","b"],loans:["l"],entry:"entry",blocks});
const check=(a,b)=>{if(a!==b)throw Error(JSON.stringify({a,b}))};
// Independent one-resource symbolic oracle, distinct representation:
// U=unallocated, A/B=live owner, L=shared loan on A, D=retired.
const ops=[alloc,drop,move,back,borrow,end,read];
const table={U:["A",null,null,null,null,null,null],A:[null,"D","B",null,"L",null,"A"],B:[null,null,null,"A",null,null,null],L:[null,null,null,null,null,"A","L"],D:[null,null,null,null,null,null,null]};
const seq=[[],...ops.map(o=>[o]),...ops.flatMap(o=>ops.map(p=>[o,p]))];
const walk=(s,os)=>{for(const o of os){if(s===null)return null;s=table[s][ops.indexOf(o)]}return s};
let cases=0,accepted=0;
for(const left of seq)for(const right of seq)for(const cleanup of [[],[drop],[back,drop],[end,drop]]){
 const a=walk("A",left),b=walk("A",right),c=a!==null&&a===b?walk(a,cleanup):null;
 const expected=c==="D"?"accept":"reject";
 const graph=doc([block("entry",[alloc],{op:"branch",yes:"left",no:"right"}),block("left",left,go("join")),block("right",right,go("join")),block("join",cleanup,term("return"))]);
 const r=checkResourceCfg(graph);check(r.verdict,expected);cases++;if(expected==="accept")accepted++;
}
const exceptional=doc([block("entry",[alloc],{op:"may_fail",normal:"normal",exceptional:"unwind"}),block("normal",[drop],term("return")),block("unwind",[drop],term("throw"))]);
check(checkResourceCfg(exceptional).verdict,"accept");
exceptional.blocks[2].ops=[];check(checkResourceCfg(exceptional).reason,"outstanding_exit_debt");
const loop=doc([block("entry",[alloc],go("head")),block("head",[],{op:"branch",yes:"body",no:"exit"}),block("body",[borrow,read,end],go("head")),block("exit",[drop],term("return"))]);
check(checkResourceCfg(loop).verdict,"accept");loop.blocks[2].ops=[borrow];check(checkResourceCfg(loop).reason,"incompatible_join");
const two=doc([block("entry",[alloc,{op:"alloc",resource:"s",owner:"b"},{op:"borrow",owner:"b",loan:"l",kind:"mutable"},{op:"write",loan:"l"},drop,end,{op:"drop",owner:"b"}],term("return"))]);two.resources.push("s");check(checkResourceCfg(two).verdict,"accept");
const controls=[
 [alloc,drop,drop],[alloc,borrow,drop],[alloc,move,read],[alloc,borrow,{op:"suspend"}],[alloc,drop,alloc],
 [alloc,{op:"borrow",owner:"a",loan:"l",kind:"mutable"},read],[alloc,borrow,{op:"write",loan:"l"}]
];
for(const os of controls)check(checkResourceCfg(doc([block("entry",os,term("return"))])).verdict,"reject");
console.log(JSON.stringify({diamond_cases:cases,accepted,denied:cases-accepted,negative_controls:controls.length+2,positive_exceptional:1,positive_loop:1,positive_two_resource:1}));
