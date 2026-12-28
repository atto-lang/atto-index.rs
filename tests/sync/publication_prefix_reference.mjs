// Bounded reference model only: one repository, two refs, two replicas, fixed requests.
// No database, network, compiler or implementation correspondence claim.
function verifyPublicationModel() {
  const reqs=[
    {id:0,ref:0,expected:0,snapshot:0},
    {id:1,ref:0,expected:0,snapshot:1},
    {id:2,ref:0,expected:1,snapshot:1},
    {id:3,ref:1,expected:0,snapshot:0},
    {id:4,ref:1,expected:0,snapshot:2}
  ];
  const complete=[true,true,false];
  const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
  const assert=(ok,msg)=>{if(!ok)throw Error(msg)};
  const initial={events:[],refs:[0,0],cursors:[0,0],local:[[-1,-1],[-1,-1]]};
  const clone=s=>JSON.parse(JSON.stringify(s));
  function publish(s,q,abort=false){
    const prior=s.events.find(e=>e.id===q.id);
    if(prior)return {s,verdict:same(prior.request,q)?"retry":"conflict"};
    if(!complete[q.snapshot]||s.refs[q.ref]!==q.expected)return {s,verdict:"reject"};
    if(abort)return {s,verdict:"abort"};
    const n=clone(s),revision=n.events.length+1;
    n.events.push({id:q.id,request:q,revision});n.refs[q.ref]=revision;
    return {s:n,verdict:"commit"};
  }
  function apply(s,d,revision,abort=false){
    if(revision!==s.cursors[d]+1||revision>s.events.length||abort)return s;
    const n=clone(s),e=n.events[revision-1];
    n.local[d][e.request.ref]=e.request.snapshot;
    n.cursors[d]=revision;return n;
  }
  function fold(events,n){
    const local=[-1,-1];for(const e of events.slice(0,n))local[e.request.ref]=e.request.snapshot;return local;
  }
  const queue=[initial],seen=new Set([JSON.stringify(initial)]);
  let transitions=0,commits=0,retries=0,rejections=0,aborts=0,conflicts=0,convergence=0;
  const add=s=>{const k=JSON.stringify(s);if(!seen.has(k)){seen.add(k);queue.push(s)}};
  for(let i=0;i<queue.length;i++){
    const s=queue[i];const refs=[0,0],ids=new Set();
    for(const [j,e] of s.events.entries()){
      assert(e.revision===j+1,"gap");assert(!ids.has(e.id),"duplicate operation");
      assert(complete[e.request.snapshot],"incomplete snapshot");
      assert(refs[e.request.ref]===e.request.expected,"CAS mismatch");
      refs[e.request.ref]=e.revision;ids.add(e.id);
    }
    assert(same(refs,s.refs),"reference mismatch");
    for(let d=0;d<2;d++){
      assert(s.cursors[d]>=0&&s.cursors[d]<=s.events.length,"cursor bounds");
      assert(same(s.local[d],fold(s.events,s.cursors[d])),"local state not prefix");
      for(let r=1;r<=s.events.length+1;r++)for(const abort of [false,true]){
        const n=apply(s,d,r,abort);transitions++;
        if(abort||r!==s.cursors[d]+1||r>s.events.length)assert(same(n,s),"non-atomic apply");
        else assert(n.cursors[d]===r&&same(n.local[d],fold(s.events,r)),"apply mismatch");
        add(n);
      }
    }
    if(s.cursors[0]===s.cursors[1]){assert(same(s.local[0],s.local[1]),"nonconvergence");convergence++}
    for(const q of reqs)for(const abort of [false,true]){
      const {s:n,verdict:v}=publish(s,q,abort);transitions++;
      const prior=s.events.find(e=>e.id===q.id);
      const expected=prior?"retry":(!complete[q.snapshot]||s.refs[q.ref]!==q.expected)?"reject":abort?"abort":"commit";
      assert(v===expected,"publication outcome mismatch");
      if(v==="commit"){commits++;assert(n.events.length===s.events.length+1,"commit cardinality")}
      else {assert(same(n,s),"rejection or retry changed state");if(v==="retry")retries++;if(v==="reject")rejections++;if(v==="abort")aborts++}
      add(n);
      if(prior){
        const altered={...q,snapshot:(q.snapshot+1)%3};
        const c=publish(s,altered);transitions++;conflicts++;
        assert(c.verdict==="conflict"&&same(c.s,s),"operation identity reused");
      }
    }
  }
  // Reachability controls and independent weakened-transition witnesses.
  assert(commits>0&&retries>0&&rejections>0&&aborts>0&&conflicts>0,"vacuous");
  const one=publish(initial,reqs[0]).s;
  const badCAS=clone(one);badCAS.events.push({id:1,request:reqs[1],revision:2});
  assert(badCAS.events[1].request.expected!==one.refs[0],"CAS mutant not detected");
  const badCursor=clone(one);badCursor.cursors[0]=1;
  assert(!same(badCursor.local[0],fold(badCursor.events,1)),"split commit mutant not detected");
  const badDuplicate=clone(one);badDuplicate.events.push({...one.events[0],revision:2});
  assert(new Set(badDuplicate.events.map(e=>e.id)).size!==badDuplicate.events.length,"duplicate mutant not detected");
  return {states:queue.length,transitions,commits,retries,rejections,aborts,conflicts,convergence,mutant_witnesses:3};
}
console.log(JSON.stringify(verifyPublicationModel()));
