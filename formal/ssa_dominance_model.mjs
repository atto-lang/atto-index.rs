// Host-only executable reference model for a future checked SSA facts profile.
// Blocks are numbered densely; edges are explicit; entry block is zero.
// This verifies supplied graph structure, not source-to-CFG correspondence.
function dominance(successors) {
  const n=successors.length;
  if(n<1||n>128)throw Error('block budget');
  const pred=Array.from({length:n},()=>[]);
  for(let b=0;b<n;b++){
    if(!Array.isArray(successors[b])||successors[b].length>n)throw Error('edge budget');
    const seen=new Set();
    for(const s of successors[b]){
      if(!Number.isInteger(s)||s<=0||s>=n||seen.has(s))throw Error('invalid edge');
      seen.add(s);pred[s].push(b);
    }
  }
  const reachable=new Set([0]), work=[0];
  while(work.length)for(const s of successors[work.pop()])if(!reachable.has(s)){reachable.add(s);work.push(s);}
  if(reachable.size!==n)throw Error('unreachable block');
  const bit=b=>1n<<BigInt(b);
  const all=(1n<<BigInt(n))-1n;
  const dom=Array(n).fill(all);dom[0]=1n;
  // Each changed pass removes at least one of at most n*n bits.
  for(let pass=0;pass<=n*n;pass++){
    let changed=false;
    for(let b=1;b<n;b++){
      let d=all;for(const p of pred[b])d&=dom[p];d|=bit(b);
      if(d!==dom[b]){dom[b]=d;changed=true;}
    }
    if(!changed)return {pred,dominates:(a,b)=>(dom[b]&bit(a))!==0n};
  }
  throw Error('nonconvergent dominance');
}
function verifySSA(blocks) {
  const {pred,dominates}=dominance(blocks.map(b=>b.successors));
  const definitions=new Map();
  let count=0;
  for(let b=0;b<blocks.length;b++){
    const {phis,ops}=blocks[b];
    if(!Array.isArray(phis)||!Array.isArray(ops))throw Error('missing inventory');
    for(const [pos,items] of [[-1,phis],[0,ops]]){
      for(let i=0;i<items.length;i++){
        const item=items[i];
        if(++count>4096||typeof item.id!=='string'||item.id.length<1||item.id.length>128||definitions.has(item.id))throw Error('definition identity');
        definitions.set(item.id,{block:b,pos:pos===-1?-1:i});
      }
    }
  }
  function available(id,b,pos){
    const d=definitions.get(id);
    return d!==undefined&&(d.block===b?d.pos<pos:dominates(d.block,b));
  }
  let uses=0;
  for(let b=0;b<blocks.length;b++){
    const {phis,ops}=blocks[b];
    for(const p of phis){
      if(b===0||!Array.isArray(p.inputs)||p.inputs.length!==pred[b].length)throw Error('phi predecessor inventory');
      const seen=new Set();
      for(const input of p.inputs){
        if(++uses>16384||!pred[b].includes(input.from)||seen.has(input.from)||!available(input.id,input.from,blocks[input.from].ops.length))throw Error('invalid phi edge use');
        seen.add(input.from);
      }
    }
    for(let i=0;i<ops.length;i++){
      if(!Array.isArray(ops[i].uses))throw Error('missing operand inventory');
      for(const id of ops[i].uses)if(++uses>16384||!available(id,b,i))throw Error('invalid definition use');
    }
  }
  return true;
}
function reachableWithout(succ,excluded){
  const seen=new Set(),q=excluded===0?[]:[0];
  while(q.length){const b=q.pop();if(b===excluded||seen.has(b))continue;seen.add(b);q.push(...succ[b]);}
  return seen;
}
function model(){
  let graphs=0,reachable=0,pairs=0;
  for(let n=1;n<=4;n++){
    const possible=[];for(let a=0;a<n;a++)for(let b=1;b<n;b++)possible.push([a,b]);
    for(let mask=0;mask<2**possible.length;mask++){
      const succ=Array.from({length:n},()=>[]);
      possible.forEach(([a,b],i)=>{if(mask&(1<<i))succ[a].push(b);});
      graphs++;
      const expected=reachableWithout(succ,-1).size===n;
      let result;try{result=dominance(succ)}catch(e){if(expected)throw e;}
      if(Boolean(result)!==expected)throw Error('reachability disagreement');
      if(!result)continue;
      reachable++;
      for(let a=0;a<n;a++){
        const avoiding=reachableWithout(succ,a);
        for(let b=0;b<n;b++){
          if(result.dominates(a,b)!==!avoiding.has(b))throw Error('dominance disagreement');
          pairs++;
        }
      }
    }
  }
  const op=(id,...uses)=>({id,uses});
  const block=(successors,ops=[],phis=[])=>({successors,ops,phis});
  const phi=(id,...inputs)=>({id,inputs});
  const input=(from,id)=>({from,id});
  const diamond=[block([1,2],[op('entry')]),block([3],[op('left','entry')]),block([3],[op('right','entry')]),block([],[op('out','join')],[phi('join',input(1,'left'),input(2,'right'))])];
  const loop=[block([1],[op('init')]),block([2,3],[op('cond','i')],[phi('i',input(0,'init'),input(2,'next'))]),block([1],[op('next','i')]),block([],[op('out','i')])];
  const tests=[[diamond,true],[loop,true]];
  const mutate=(graph,fn)=>{const copy=JSON.parse(JSON.stringify(graph));fn(copy);tests.push([copy,false]);};
  mutate(diamond,g=>g[3].ops[0].uses=['left']);
  mutate(diamond,g=>g[3].phis[0].inputs[0].id='right');
  mutate(diamond,g=>g[3].phis[0].inputs.pop());
  mutate(diamond,g=>g[3].phis[0].inputs[1].from=1);
  mutate(diamond,g=>g[3].phis[0].inputs[1].from=0);
  mutate(diamond,g=>g[3].ops[0].uses=['out']);
  mutate(diamond,g=>g[1].ops[0].id='entry');
  mutate(diamond,g=>g[0].ops[0].uses=['absent']);
  mutate(diamond,g=>g[0].successors=[1]);
  mutate(diamond,g=>g[3].successors=[0]);
  mutate(loop,g=>g[1].phis[0].inputs[0].id='next');
  mutate(loop,g=>g[1].ops[0].uses=['next']);
  mutate(loop,g=>g[2].successors=[1,1]);
  for(const [g,expected] of tests){let got=false;try{got=verifySSA(g)}catch(e){if(expected)throw e;}if(got!==expected)throw Error('SSA fixture disagreement');}
  return {graphs,reachable,unreachable:graphs-reachable,dominancePairs:pairs,ssaFixtures:tests.length};
}
console.log(JSON.stringify(model()));
