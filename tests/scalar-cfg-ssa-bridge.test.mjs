import {verifyScalarCfg} from '../formal/scalar_cfg_checker.mjs';
import {verifyScalarCfgViaSsa} from '../tools/scalar-cfg-ssa-bridge.mjs';
const unit='src/μ.atto',hash='a'.repeat(64);
const edge=(target,...args)=>({target,args});
const jump=(target,...args)=>({op:'jump',edge:edge(target,...args)});
const branch=(condition,yes,no)=>({op:'branch',condition,yes,no});
const ret=value=>({op:'return',value});
const p=(id,type)=>({id,type});
const c=(id,integer)=>({id,type:'int',op:'ConstantI64',integer:String(integer)});
const b=(id,params,ops,term)=>({id,params,ops,term});
const fn=(name,params,ret,blocks)=>({name,params,ret,entry:'entry',blocks});
const doc=functions=>({schema:'atto-index-scalar-cfg-v1',producer:'atto-source.net',unit,source_sha256:hash,scope:'normal-flow-scalar-ssa',functions});
let cases=0,admitted=0;
function expect(d,ok){
 let got=false,r;
 try{r=verifyScalarCfgViaSsa(d,unit,hash);got=true;}catch(e){if(ok)throw e;}
 if(got!==ok)throw Error('secondary verification disagreement');
 if(got&&(r.source_lowering_verified||r.semantic_equivalence_proved||r.merge_eligible||r.g8_certified))throw Error('overclaim');
 cases++;admitted+=Number(got);return r;
}
const clone=x=>JSON.parse(JSON.stringify(x));
const loop=doc([fn('main',[],'int',[
 b('entry',[],[c(0,0),{id:1,type:'bool',op:'ConstantBool',boolean:true}],jump('head',0,1)),
 b('head',[p(2,'int'),p(3,'bool')],[],branch(3,edge('body'),edge('exit',2))),
 b('body',[],[c(4,1),{id:5,type:'int',op:'CheckedAdd',left:2,right:4},{id:6,type:'bool',op:'ConstantBool',boolean:false}],jump('head',5,6)),
 b('exit',[p(7,'int')],[],ret(7))
])]);
expect(loop,true);
const call=doc([
 fn('inc',['int'],'int',[b('entry',[],[{id:0,type:'int',op:'Argument',integer:'0'},c(1,1),{id:2,type:'int',op:'CheckedAdd',left:0,right:1}],ret(2))]),
 fn('main',[],'int',[b('entry',[],[c(0,40),{id:1,type:'int',op:'Call',target:'inc',args:[0]},{id:2,type:'int',op:'Call',target:'inc',args:[1]}],ret(2))])
]);
const receipt=expect(call,true);
if(receipt.secondary.calls!==2)throw Error('call occurrence count');
for(const [source,mutate] of [
 [loop,d=>d.functions[0].blocks[2].term.edge.args=[6,5]],
 [loop,d=>d.functions[0].blocks[0].term.edge.args=[5,1]],
 [loop,d=>d.functions[0].blocks[0].term.edge.args=[0]],
 [loop,d=>d.functions[0].blocks[2].ops[1].left=7],
 [loop,d=>d.functions[0].blocks[2].ops[1].op='UnsupportedOpcode'],
 [loop,d=>d.functions[0].blocks[2].term=jump('entry')],
 [call,d=>d.functions[0].blocks[0].ops[0].integer='1'],
 [call,d=>d.functions[1].blocks[0].ops[1].target='missing'],
 [call,d=>d.source_sha256='b'.repeat(64)],
 [call,d=>d.functions[0].name='inc\n'],
 [call,d=>d.functions[0].blocks[0].ops[1].integer='1\n'],
 [call,d=>d.functions[0].blocks[0].ops[2].id=1]
]){
 const d=clone(source);mutate(d);expect(d,false);
}
// All 256 combinations of two two-slot edge payloads, type assignments
// and declaration/block ordering. Independent slot-type oracle.
let matrix=0,valid=0;
for(const t0 of ['int','bool'])for(const t1 of ['int','bool'])
for(const a of [0,1])for(const z of [0,1])
for(const x of [0,1])for(const y of [0,1])
for(const order of [0,1,2,3]){
 const types=[t0,t1],left=[a,z],right=[x,y];
 const value=(id,t)=>t==='int'?c(id,id):{id,type:'bool',op:'ConstantBool',boolean:true};
 const blocks=[
  b('entry',[],[value(0,t0),value(1,t1),{id:2,type:'bool',op:'ConstantBool',boolean:true}],branch(2,edge('left'),edge('right'))),
  b('left',[],[],jump('join',...left)),b('right',[],[],jump('join',...right)),
  b('join',[p(3,t0),p(4,t1)],[c(5,42)],ret(5))
 ];
 const ordered=blocks.slice(order).concat(blocks.slice(0,order));
 const expected=left.every((id,k)=>types[id]===types[k])&&right.every((id,k)=>types[id]===types[k]);
 expect(doc([fn('main',[],'int',ordered)]),expected);
 matrix++;valid+=Number(expected);
}
console.log(JSON.stringify({cases,admitted,rejected:cases-admitted,matrix,matrixAdmitted:valid}));

// Direct primary-checker admission, before any secondary normalization.
let lexicalCases=0,lexicalAdmitted=0;
function primaryExpect(d,ok){
 let got=false;
 try{verifyScalarCfg(d);got=true;}catch(e){if(ok)throw e;}
 if(got!==ok)throw Error('primary lexical admission mismatch');
 lexicalCases++;lexicalAdmitted+=Number(got);
}
const single=()=>doc([fn('main',[],'int',[b('entry',[],[c(0,1)],ret(0))])]);
for(const cp of [...Array.from({length:256},(_,i)=>i),0x2028,0x2029,0xd800,0xdc00,0xfffd,0x1f600]){
 const s=String.fromCodePoint(cp);
 let d=single();d.functions[0].entry='entry'+s;d.functions[0].blocks[0].id='entry'+s;
 primaryExpect(d,(cp>=65&&cp<=90)||(cp>=97&&cp<=122)||(cp>=48&&cp<=57)||cp===95);
 d=single();d.source_sha256+=s;primaryExpect(d,false);
 d=single();d.functions[0].blocks[0].ops[0].integer='1'+s;primaryExpect(d,cp>=48&&cp<=57);
}
for(const mutate of [
 d=>d.functions[0].blocks[0].ops[0].id=-0,
 d=>d.functions[0].blocks[0].term.value=-0,
 d=>d.functions[0].blocks[0].ops[0].id=65536,
 d=>d.functions[0].blocks[0].term.value=0.5
]){const d=single();mutate(d);primaryExpect(d,false);}
primaryExpect(single(),true);
const minusZeroConstant=single();minusZeroConstant.functions[0].blocks[0].ops[0].integer='-0';
primaryExpect(minusZeroConstant,true); // existing decimal normalization contract
console.log(JSON.stringify({lexicalCases,lexicalAdmitted,lexicalRejected:lexicalCases-lexicalAdmitted}));

// Exhaustive binary operation type admission across the canonical opcode set.
// For each case both independent checkers must agree with the signature table.
const opSignatures=[
 ['CheckedAdd','int','int'],['CheckedSubtract','int','int'],
 ['CheckedMultiply','int','int'],['CheckedDivide','int','int'],
 ['EqualI64','int','bool'],['NotEqualI64','int','bool'],
 ['LessThanI64','int','bool'],['LessThanOrEqualI64','int','bool'],
 ['GreaterThanI64','int','bool'],['GreaterThanOrEqualI64','int','bool'],
 ['EqualBool','bool','bool'],['NotEqualBool','bool','bool'],['XorBool','bool','bool']
];
let opcodeCases=0,opcodeAdmitted=0;
for(const [opcode,operand,result] of opSignatures)
for(const l of ['int','bool'])for(const r of ['int','bool'])for(const out of ['int','bool']){
 const value=(id,t)=>t==='int'?c(id,id+1):{id,type:'bool',op:'ConstantBool',boolean:true};
 const d=doc([fn('helper',[],out,[b('entry',[],[
  value(0,l),value(1,r),{id:2,type:out,op:opcode,left:0,right:1}
 ],ret(2))]),fn('main',[],'int',[b('entry',[],[c(0,42)],ret(0))])]);
 const valid=l===operand&&r===operand&&out===result;
 expect(d,valid);primaryExpect(d,valid);
 opcodeCases++;opcodeAdmitted+=Number(valid);
}
console.log(JSON.stringify({opcodeCases,opcodeAdmitted,opcodeRejected:opcodeCases-opcodeAdmitted}));

import {deriveScalarDivisionCandidates} from '../tools/scalar-cfg-ssa-bridge.mjs';
const arg=(id,slot)=>({id,type:'int',op:'Argument',integer:String(slot)});
const cmp=(id,op,left,right)=>({id,type:'bool',op,left,right});
const div=(id,left,right)=>({id,type:'int',op:'CheckedDivide',left,right});
const make=(op='GreaterThanI64',swap=false,k=0)=>doc([
 fn('divide',['int','int'],'int',[
  b('entry',[],[arg(0,0),arg(1,1),c(2,k),cmp(3,op,swap?2:1,swap?1:2)],branch(3,edge('yes'),edge('no'))),
  b('yes',[],[div(4,0,1)],ret(4)),b('no',[],[div(5,0,1)],ret(5))
 ]),fn('main',[],'int',[b('entry',[],[c(0,42)],ret(0))])
]);
let divisionCases=0;
function checkDivision(d,expected){
 const r=deriveScalarDivisionCandidates(d,unit,hash);
 const actual=r.candidates.map(x=>x.model_result);
 if(JSON.stringify(actual)!==JSON.stringify(expected))throw Error('division verdict mismatch '+JSON.stringify(actual));
 if(r.check_elision_authorized||r.source_lowering_verified||r.exceptional_flow_verified||r.candidates.some(x=>x.runtime_check!=='retain'))throw Error('candidate overclaim');
 divisionCases++;return r;
}
let positive=checkDivision(make(),['model_safe','unknown']);
if(positive.candidates[0].guards[0].taken!==true||positive.candidates[0].operand_ids[1]!==1)throw Error('guard identity');
checkDivision(make('LessThanOrEqualI64'),['unknown','model_safe']);
checkDivision(make('LessThanI64',true),['model_safe','unknown']);
checkDivision(make('NotEqualI64'),['unknown','unknown']);
checkDivision(make('LessThanI64',false,-1),['model_safe','unknown']);
checkDivision(make('EqualI64',false,-1),['unknown','unknown']);
checkDivision(make('GreaterThanI64',false,'9223372036854775807'),['contradictory_path','unknown']);
const stale=make();stale.functions[0].blocks[1].ops=[c(4,0),div(5,0,4)];stale.functions[0].blocks[1].term=ret(5);stale.functions[0].blocks[2].ops=[div(6,0,1)];stale.functions[0].blocks[2].term=ret(6);
checkDivision(stale,['unknown','unknown']);
const joined=make();joined.functions[0].blocks[1]={id:'yes',params:[],ops:[],term:jump('join')};joined.functions[0].blocks[2]={id:'no',params:[],ops:[],term:jump('join')};joined.functions[0].blocks.push(b('join',[],[div(4,0,1)],ret(4)));
checkDivision(joined,['unsupported']);
let denied=false;try{deriveScalarDivisionCandidates(make(),unit,'b'.repeat(64));}catch{denied=true;}if(!denied)throw Error('digest mismatch accepted');
divisionCases++;
console.log(JSON.stringify({divisionCandidateCases:divisionCases}));

// Independent concrete oracle, using i64 boundary values. ModelSafe must
// imply that every sampled concrete execution on that exact edge is safe.
const limits=[-(1n<<63n),-(1n<<63n)+1n,-2n,-1n,0n,1n,2n,(1n<<63n)-2n,(1n<<63n)-1n];
const ops=['LessThanI64','LessThanOrEqualI64','GreaterThanI64','GreaterThanOrEqualI64','EqualI64','NotEqualI64'];
function concreteCmp(op,a,b){
 switch(op){
  case 'LessThanI64':return a<b;
  case 'LessThanOrEqualI64':return a<=b;
  case 'GreaterThanI64':return a>b;
  case 'GreaterThanOrEqualI64':return a>=b;
  case 'EqualI64':return a===b;
  case 'NotEqualI64':return a!==b;
 }
 throw Error('unknown concrete opcode');
}
let concreteCases=0,modelSafeSamples=0;
for(const op of ops)for(const swap of [false,true])for(const k of limits){
 const r=deriveScalarDivisionCandidates(make(op,swap,k),unit,hash);
 for(const a of limits)for(const divisor of limits){
  const edge=concreteCmp(op,swap?k:divisor,swap?divisor:k)?0:1;
  const v=r.candidates[edge].model_result;
  if(v==='contradictory_path')throw Error('reachable sample rejected');
  if(v==='model_safe'){
   modelSafeSamples++;
   if(divisor===0n||(a===limits[0]&&divisor===-1n))throw Error('unsound division candidate');
  }
  concreteCases++;
 }
}
if(modelSafeSamples===0)throw Error('vacuous concrete oracle');
console.log(JSON.stringify({concreteCases,modelSafeSamples}));

import {createHash as bindingHash} from 'node:crypto';
import {deriveBoundDivisionCandidates} from '../tools/scalar-division-bound.mjs';
const boundSource=Buffer.from('synthetic source identity only');
const byteHash=b=>bindingHash('sha256').update(b).digest('hex');
const boundDoc=make();boundDoc.source_sha256=byteHash(boundSource);
const boundBytes=Buffer.from(JSON.stringify(boundDoc));
const boundPins={unit,producer:boundDoc.producer,source_sha256:boundDoc.source_sha256,cfg_sha256:byteHash(boundBytes)};
const bound=deriveBoundDivisionCandidates(boundSource,boundBytes,boundPins);
if(bound.candidates[0].model_result!=='model_safe'||bound.identity.cfg_sha256!==boundPins.cfg_sha256||bound.producer_attested||bound.check_elision_authorized)throw Error('bound candidate mismatch');
let changedDenied=false;try{deriveBoundDivisionCandidates(boundSource,Buffer.concat([boundBytes,Buffer.from('\n')]),boundPins);}catch{changedDenied=true;}if(!changedDenied)throw Error('stale CFG bytes accepted');
console.log(JSON.stringify({boundPipelineCases:2}));
