// Host-only finite frame/cleanup protocol reference model.
function verify() {
  // Restricted frame model: one frame, two resources, at most one loan per resource.
  const names=["a","b"], reasons=["return","throw","cancel"];
  const ops=["acquire:a","acquire:b","borrow:a","borrow:b","release:a","release:b",
    "pin","unpin","relocate","suspend","resume","return","throw","cancel","cleanup","finish"];
  const init={phase:"running",pinned:false,stack:[],seen:[],loans:[],dropped:[],reason:null};
  const sorted=a=>a.slice().sort();
  const canonical=s=>JSON.stringify({...s,seen:sorted(s.seen),loans:sorted(s.loans)});
  const check=(ok,msg)=>{if(!ok)throw Error(msg)};
  function transition(s,op,mutant="") {
    const [kind,id]=op.split(":");
    const n={...s,stack:s.stack.slice(),seen:s.seen.slice(),loans:s.loans.slice(),dropped:s.dropped.slice()};
    const running=s.phase==="running", active=s.loans.length>0;
    switch(kind){
      case "acquire": if(!running||s.seen.includes(id))return null;n.stack.push(id);n.seen.push(id);break;
      case "borrow": if(!running||!s.stack.includes(id)||s.loans.includes(id))return null;n.loans.push(id);break;
      case "release": if(!running||!s.loans.includes(id))return null;n.loans=n.loans.filter(x=>x!==id);break;
      case "pin": if(!running||s.pinned||active)return null;n.pinned=true;break;
      case "unpin": if(!running||!s.pinned||(active&&mutant!=="unpin_live"))return null;n.pinned=false;break;
      case "relocate": if(!running||s.pinned||active)return null;break;
      case "suspend": if(!running||(active&&!s.pinned&&mutant!=="suspend_unpinned"))return null;n.phase="suspended";break;
      case "resume": if(s.phase!=="suspended")return null;n.phase="running";break;
      case "return": case "throw": case "cancel":
        if(!running&&!(kind==="cancel"&&s.phase==="suspended"))return null;
        n.phase="unwinding";n.reason=kind;
        // Abstract lexical loan-end before resource destruction; not a claim
        // about arbitrary escaping loans or real continuation cancellation.
        n.loans=[];break;
      case "cleanup": if(s.phase!=="unwinding"||!s.stack.length||active)return null;
        n.dropped.push(mutant==="fifo"?n.stack.shift():n.stack.pop());break;
      case "finish": if(s.phase!=="unwinding"||(s.stack.length&&mutant!=="skip_cleanup")||active)return null;
        n.phase="done";n.pinned=false;break;
      default:throw Error("unknown operation");
    }
    return n;
  }
  // Independent relational specification: allowed successors are constructed
  // by phase, from explicit capability conditions, not a dispatch on op.
  function relation(s){
    const out=new Map(), add=(op,changes={})=>out.set(op,{...s,...changes});
    if(s.phase==="running"){
      for(const x of names){
        if(!s.seen.includes(x))add("acquire:"+x,{seen:[...s.seen,x],stack:[...s.stack,x]});
        if(s.stack.includes(x)&&!s.loans.includes(x))add("borrow:"+x,{loans:[...s.loans,x]});
        if(s.loans.includes(x))add("release:"+x,{loans:s.loans.filter(y=>y!==x)});
      }
      if(s.loans.length===0){
        if(s.pinned)add("unpin",{pinned:false});
        else {add("pin",{pinned:true});add("relocate");}
      }
      if(s.pinned||!s.loans.length)add("suspend",{phase:"suspended"});
      for(const reason of reasons)add(reason,{phase:"unwinding",reason,loans:[]});
    }else if(s.phase==="suspended"){
      add("resume",{phase:"running"});
      add("cancel",{phase:"unwinding",reason:"cancel",loans:[]});
    }else if(s.phase==="unwinding"){
      if(s.stack.length)add("cleanup",{stack:s.stack.slice(0,-1),dropped:[...s.dropped,s.stack.at(-1)]});
      else add("finish",{phase:"done",pinned:false});
    }
    return out;
  }
  const reached=new Map([[canonical(init),init]]), todo=[init];let transitions=0,accepted=0,terminal=0,cleanupPaths=0;
  const mutants=new Set();
  while(todo.length){
    const s=todo.pop();
    check(new Set(s.seen).size===s.seen.length,"allocation reuse");
    check(new Set([...s.stack,...s.dropped]).size===s.seen.length,"unique destruction or live");
    check(sorted([...s.stack,...s.dropped]).join()===sorted(s.seen).join(),"conservation");
    check(s.loans.every(x=>s.stack.includes(x)),"dangling loan");
    check(s.phase!=="suspended"||s.pinned||s.loans.length===0,"unpinned suspension");
    if(s.phase==="unwinding"||s.phase==="done"){
      check(reasons.includes(s.reason)&&!s.loans.length,"unwind state");
      check(s.dropped.join()===s.seen.slice().reverse().slice(0,s.dropped.length).join(),"LIFO");
      let z=s, k=0;
      while(z.phase==="unwinding"){z=transition(z,z.stack.length?"cleanup":"finish");check(!!z,"cleanup stuck");k++;check(k<=3,"cleanup bound");}
      check(z.phase==="done"&&z.stack.length===0&&z.dropped.length===z.seen.length,"cleanup completion");
      cleanupPaths++;
    }
    if(s.phase==="done"){terminal++;check(!s.pinned&&!s.stack.length&&!s.loans.length,"terminal obligation");}
    const spec=relation(s);
    for(const op of ops){
      const a=transition(s,op),b=spec.get(op)??null;
      check((a?canonical(a):null)===(b?canonical(b):null),"relation mismatch "+op);
      transitions++;
      if(a){accepted++;const k=canonical(a);if(!reached.has(k)){reached.set(k,a);todo.push(a);}}
      for(const m of ["unpin_live","suspend_unpinned","fifo","skip_cleanup"]){
        const x=transition(s,op,m);
        if((x?canonical(x):null)!==(b?canonical(b):null))mutants.add(m);
      }
    }
  }
  check(mutants.size===4,"mutation adequacy");
  return {reachable_states:reached.size,transitions,accepted,rejected:transitions-accepted,terminal_states:terminal,cleanup_completion_checks:cleanupPaths,detected_mutations:[...mutants].sort()};
}
console.log(JSON.stringify(verify()));
