import {admitBorrowReport} from '../formal/borrow_report_admission.mjs';
const expected={compilerGitSha:"a".repeat(40),sourceSha256:"b".repeat(64),case:"test",function:"main"};
const init=(owner)=>({op:"Init",owner,copy:false,send:false}),read=owner=>({op:"Read",owner}),move=(from,into)=>({op:"Move",from,into}),drop=owner=>({op:"Drop",owner}),borrow=(owner,loan,kind)=>({op:"Borrow",owner,loan,kind}),end=loan=>({op:"EndBorrow",loan}),ret={op:"Return"};
function fixture(blocks){let n=0;const graph=blocks.map(([id,ops,successors])=>({id,successors,instructions:ops.map(op=>({instructionId:++n,sourceNodeId:1048577,effect:op.op==="Return"?"Control":"Ownership",op}))}));return {schema:"atto-borrow-backend-report-v1",backend:"rs",compilerGitSha:expected.compilerGitSha,case:expected.case,function:expected.function,mir:{version:"atto-borrow-mir-v1",producer:{compilerGitSha:expected.compilerGitSha,sourceSha256:expected.sourceSha256,sourceUnitId:1,functionId:1},entry:0,expectedInstructionIds:Array.from({length:n},(_,i)=>i+1),blocks:graph}};}
const check=(got,want)=>{if(got!==want)throw Error(String(got)+" != "+want)};

expected.sourcePath='src/fixture.atto';
const note='atto-source.rs borrow_export structured-cfg-v1; census = event stream (not independent)';
function envelope(ops,verdict='accept',prefix=false){
 const d=fixture([[0,ops,[]]]);
 return {...d,sourcePath:expected.sourcePath,local:verdict==='accept'?{verdict:'accept',code:null}:{verdict:'reject',code:'E_MOVED',message:'test'},note:note+(prefix?'; prefix-at-local-error':'')};
}
const good=()=>envelope([init(1),read(1),ret]);
const bad=()=>envelope([init(1),move(1,2),read(1),ret],'reject',true);
const unavailable=()=>{const d=good();delete d.mir;d.mirUnavailable='reborrow';return d;};
let semantic=0,malformed=0;
for(const [d,want] of [
 [good(),'RECORDED_EVENTS_AGREE_ACCEPT'],
 [bad(),'DIAGNOSTIC_PREFIX_AGREE_REJECT'],
 [envelope([init(1),drop(1),read(1),ret]),'REPLAY_DISAGREEMENT'],
 [envelope([init(1),ret],'reject',true),'REPLAY_DISAGREEMENT'],
 [envelope([init(1),{op:'DeepCopy',from:1,into:2,graphProven:true},ret]),'REPLAY_INCONCLUSIVE'],
 [unavailable(),'GRAPH_UNAVAILABLE']
]){
 const result=admitBorrowReport(d,expected);check(result.status,want);check(result.check_elision,false);
 check(result.source_bound,want!=='GRAPH_UNAVAILABLE');semantic++;
}
const mutants=[
 d=>d.sourcePath='other.atto',d=>d.case='other',d=>d.function='other',d=>d.compilerGitSha='c'.repeat(40),
 d=>d.mir.producer.sourceSha256='c'.repeat(64),d=>d.mir.producer.compilerGitSha='c'.repeat(40),
 d=>d.note+='; forged',d=>d.note+='; prefix-at-local-error',d=>d.local={verdict:'reject',code:'E_MOVED',message:'bad'},
 d=>d.local.code='E_MOVED',d=>d.local.message='extra',d=>d.local.verdict='unknown',d=>d.mirUnavailable='both',
 d=>{delete d.mir;},d=>d.mir=null,d=>d.extra=true,d=>d.mir.expectedInstructionIds.pop(),
 d=>d.mir.blocks[0].instructions[0].effect='Control'
];
for(const mutate of mutants){const d=good();mutate(d);let threw=false;try{admitBorrowReport(d,expected)}catch{threw=true}check(threw,true);malformed++;}
for(const mutate of [d=>d.mirUnavailable='',d=>d.mirUnavailable=null,d=>d.note+='; prefix-at-local-error']){
 const d=unavailable();mutate(d);let threw=false;try{admitBorrowReport(d,expected)}catch{threw=true}check(threw,true);malformed++;
}
check(semantic,6);check(malformed,21);
console.log('BORROW_REPORT_ADMISSION_PASS semantic='+semantic+' malformed='+malformed+' RECORDED_EVENTS_ONLY');
