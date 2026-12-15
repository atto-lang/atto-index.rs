import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {bindScalarCfgBytes} from '../tools/scalar-cfg-byte-binding.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const source=Buffer.from('// μ\npub fnc main(): int { return 42; }\n');
const doc={schema:'atto-index-scalar-cfg-v1',producer:'atto-source.rs',unit:'src/μ.atto',
 source_sha256:sha(source),scope:'normal-flow-scalar-ssa',functions:[]};
const cfg=Buffer.from(JSON.stringify(doc));
const pins={unit:doc.unit,producer:doc.producer,source_sha256:sha(source),cfg_sha256:sha(cfg)};
let cases=0;
function pass(s,c,p){const r=bindScalarCfgBytes(s,c,p);assert.deepEqual(r.doc,doc);
 assert.equal(r.identity.source_sha256,sha(s));assert.equal(r.identity.cfg_sha256,sha(c));
 assert.equal(r.identity.producer_attested,false);assert.equal(r.identity.check_elision_authorized,false);cases++;}
function deny(s,c,p){assert.throws(()=>bindScalarCfgBytes(s,c,p));cases++;}
pass(source,cfg,pins);
const lf=Buffer.concat([cfg,Buffer.from('\n')]);pass(source,lf,{...pins,cfg_sha256:sha(lf)});
deny(Buffer.from(source.toString().replace('42','43')),cfg,pins);
deny(source,lf,pins);
deny(source,cfg,{...pins,unit:'src/other.atto'});
deny(source,cfg,{...pins,producer:'atto-source.net'});
deny(source,cfg,{...pins,cfg_sha256:'A'.repeat(64)});
for(const raw of [JSON.stringify(doc).replace('"producer":','"producer":"atto-source.rs","producer":'),
 ' '+JSON.stringify(doc), '\ufeff'+JSON.stringify(doc),JSON.stringify(doc)+'\r\n',JSON.stringify(doc)+'\n\n',
 JSON.stringify({...doc,source_sha256:'0'.repeat(64)}),JSON.stringify({...doc,scope:'other'})]){
 const b=Buffer.from(raw);deny(source,b,{...pins,cfg_sha256:sha(b)});
}
const bad=Buffer.from([0xff]);deny(bad,cfg,{...pins,source_sha256:sha(bad)});
deny(source,bad,{...pins,cfg_sha256:sha(bad)});
const large=Buffer.alloc(1048577,65);deny(source,large,{...pins,cfg_sha256:sha(large)});
deny(large,cfg,{...pins,source_sha256:sha(large)});
deny(source,Buffer.alloc(0),{...pins,cfg_sha256:sha(Buffer.alloc(0))});
console.log(JSON.stringify({byteBindingCases:cases}));
