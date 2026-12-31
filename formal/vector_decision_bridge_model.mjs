// Finite bridge admission and rank preservation model; not Rust refinement.
function verify() {
    const ids = ["file:x","symbol:x","symbol:file:x"];
    function lists(max) {
        const out = [[]];
        for (let n=1;n<=max;n++) {
            for (const prev of out.filter(x=>x.length===n-1)) for(const id of ids) out.push([...prev,id]);
        }
        return out;
    }
    function bridge(channels,payloads,omit="") {
        const ranks=new Map();
        for(let lane=0;lane<channels.length;lane++) {
            for(let i=0;i<channels[lane].length;i++) {
                const id=channels[lane][i];
                const row=ranks.get(id)??[null,null,null];
                if(row[lane]!==null&&omit!=="channel_duplicate")return null;
                row[lane]=i+1;
                ranks.set(id,row);
            }
        }
        if(payloads.length===0)return null;
        if(ranks.size!==payloads.length&&omit!=="count")return null;
        const seen=new Set(),out=new Map();
        for(const id of payloads) {
            if(seen.has(id)&&omit!=="payload_duplicate")return null;
            seen.add(id);
            if(!ranks.has(id)&&omit!=="foreign")return null;
            out.set(id,ranks.get(id)??[null,null,null]);
        }
        return out;
    }
    const counters={channel_duplicate:0,count:0,payload_duplicate:0,foreign:0};
    let cases=0,accepted=0,rankChecks=0;
    for(const a of lists(2))for(const b of lists(2))for(const c of lists(2))for(const p of lists(3)) {
        const ch=[a,b,c];
        const sorted=ids.filter(id=>ch.some(lane=>lane.includes(id))).sort();
        const noDup=ch.every(lane=>lane.every((id,i)=>lane.indexOf(id)===i));
        const valid=noDup&&p.length>0&&p.slice().sort().join("|")===sorted.join("|");
        const got=bridge(ch,p);
        if(Boolean(got)!==valid)throw Error("admission mismatch");
        cases++;
        if(valid) {
            accepted++;
            for(const id of p) {
                const expected=ch.map(lane=>lane.includes(id)?lane.indexOf(id)+1:null);
                if(JSON.stringify(got.get(id))!==JSON.stringify(expected))throw Error("rank mismatch");
                rankChecks++;
            }
        } else for(const mutant of Object.keys(counters)) if(bridge(ch,p,mutant)) counters[mutant]++;
    }
    if(Object.values(counters).some(x=>x===0))throw Error("vacuous mutation");
    // Kind is restricted to a fixed alphabet without a colon; the first colon
    // is therefore an unambiguous delimiter, even with colons in the key.
    const kinds=["concept","file","symbol","commit","pr","test","spec","proof","repository"];
    const keys=["x",":x","x:", "symbol:x","file:x","::","é"];
    const encodings=new Map();
    for(const kind of kinds)for(const key of keys) {
        const encoded=kind+":"+key;
        if(encodings.has(encoded))throw Error("typed identity collision");
        if(encoded.slice(0,encoded.indexOf(":"))!==kind||encoded.slice(encoded.indexOf(":")+1)!==key)throw Error("round trip");
        encodings.set(encoded,[kind,key]);
    }
    return {cases,accepted,rankChecks,counters,identityCases:encodings.size};
}
console.log(JSON.stringify(verify()));
