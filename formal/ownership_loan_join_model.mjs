// Closed single-resource, two-loan-slot ownership reference model. Host only.
function main() {
  const ops = ["move:A","move:B","read:A","read:B","write:A","write:B","share:0","share:1","exclusive:0","exclusive:1","release:0","release:1","loan_read:0","loan_read:1","loan_write:0","loan_write:1","drop:A","drop:B","suspend"];
  const initial = {owner:"A",loans:["-","-"],drops:0};
  const key = s => JSON.stringify(s);
  function step(s, op) {
    const [kind,arg]=op.split(":");
    const i=Number(arg), l=s.loans, active=l.some(x=>x!=="-"), exclusive=l.includes("X");
    const next={owner:s.owner,loans:l.slice(),drops:s.drops};
    switch(kind) {
      case "move": if (!s.owner || active || s.owner===arg) return null; next.owner=arg;break;
      case "read": if(s.owner!==arg || exclusive) return null;break;
      case "write": if(s.owner!==arg || active) return null;break;
      case "share": if(!s.owner || exclusive || l[i]!=="-") return null;next.loans[i]="R";break;
      case "exclusive": if(!s.owner || active) return null;next.loans[i]="X";break;
      case "release": if(l[i]==="-") return null;next.loans[i]="-";break;
      case "loan_read": if(l[i]==="-") return null;break;
      case "loan_write": if(l[i]!=="X") return null;break;
      case "drop": if(s.owner!==arg || active) return null;next.owner=null;next.drops++;break;
      case "suspend": if(active) return null;break;
      default: throw Error("unknown op");
    }
    return next;
  }
  // Independent capability-set oracle. Owner holds read/write authority only
  // when the corresponding loan capabilities permit it. Drop is a spent token.
  function oracle(tokens,op) {
    const [kind,arg]=op.split(":");
    const owner=["A","B"].find(x=>tokens.has("owner:"+x));
    const readLoans=["0","1"].filter(x=>tokens.has("R:"+x));
    const writeLoans=["0","1"].filter(x=>tokens.has("X:"+x));
    const borrowed=readLoans.concat(writeLoans);
    const allowed={
      move:!!owner && owner!==arg && borrowed.length===0,
      read:owner===arg && writeLoans.length===0,
      write:owner===arg && borrowed.length===0,
      share:!!owner && writeLoans.length===0 && !borrowed.includes(arg),
      exclusive:!!owner && borrowed.length===0,
      release:borrowed.includes(arg),
      loan_read:borrowed.includes(arg),
      loan_write:writeLoans.includes(arg),
      drop:owner===arg && borrowed.length===0,
      suspend:borrowed.length===0
    };
    if(!allowed[kind]) return null;
    const out=new Set(tokens);
    if(kind==="move"){out.delete("owner:"+owner);out.add("owner:"+arg);}
    if(kind==="share")out.add("R:"+arg);
    if(kind==="exclusive")out.add("X:"+arg);
    if(kind==="release"){out.delete("R:"+arg);out.delete("X:"+arg);}
    if(kind==="drop"){out.delete("owner:"+arg);out.add("spent");}
    return out;
  }
  function decode(t) {
    return {owner:["A","B"].find(x=>t.has("owner:"+x))??null,
      loans:["0","1"].map(i=>t.has("R:"+i)?"R":t.has("X:"+i)?"X":"-"),
      drops:t.has("spent")?1:0};
  }
  function check(ok,msg){if(!ok)throw Error(msg);}
  const states=new Map([[key(initial),initial]]), todo=[initial];
  let transitions=0,admitted=0;
  while(todo.length){
    const s=todo.pop();
    check((s.owner!==null)===(s.drops===0),"owner/drop invariant");
    check(s.drops<=1 && (s.owner!==null||s.loans.every(x=>x==="-")),"drop invariant");
    check(!s.loans.includes("X")||s.loans.filter(x=>x!=="-").length===1,"exclusive invariant");
    const tokens=new Set(s.owner?["owner:"+s.owner]:["spent"]);
    s.loans.forEach((x,i)=>{if(x!=="-")tokens.add(x+":"+i);});
    for(const op of ops){
      const a=step(s,op),b=oracle(tokens,op);
      check((a===null)===(b===null),"admission mismatch "+op);
      transitions++;
      if(a){admitted++;check(key(a)===key(decode(b)),"transition mismatch "+op);if(!states.has(key(a))){states.set(key(a),a);todo.push(a);}}
    }
  }
  // Two alternative paths, then a shared suffix. Strict join admits only
  // identical states. The oracle replays each path independently.
  const words=[[],...ops.map(x=>[x]),...ops.flatMap(x=>ops.map(y=>[x,y]))];
  const suffixes=[[],...ops.map(x=>[x])];
  function replay(s,word){for(const op of word){s=step(s,op);if(!s)return null;}return s;}
  function replayOracle(word){let t=new Set(["owner:A"]);for(const op of word){t=oracle(t,op);if(!t)return null;}return decode(t);}
  let branches=0,joins=0,terminal=0;
  for(const left of words)for(const right of words){
    const a=replay(initial,left),b=replay(initial,right);
    const oa=replayOracle(left),ob=replayOracle(right);
    const join=a&&b&&key(a)===key(b)?a:null;
    const oracleJoin=oa&&ob&&key(oa)===key(ob);
    check(!!join===!!oracleJoin,"join mismatch");
    if(join)joins++;
    for(const suffix of suffixes){
      const c=join?replay(join,suffix):null;
      const l=replayOracle(left.concat(suffix)),r=replayOracle(right.concat(suffix));
      const expected=oracleJoin&&l&&r&&key(l)===key(r)?l:null;
      check(key(c)===key(expected),"path replay mismatch");
      branches++;
      if(c&&c.drops===1&&c.owner===null){check(c.loans.every(x=>x==="-"),"terminal loan");terminal++;}
    }
  }
  return {reachable_states:states.size,transitions,admitted,rejected:transitions-admitted,branch_pairs:words.length**2,admitted_joins:joins,branch_suffix_cases:branches,terminal_cases:terminal};
}
console.log(JSON.stringify(main()));
