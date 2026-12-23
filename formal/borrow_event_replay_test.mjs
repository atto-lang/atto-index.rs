import {replayBorrowReceipt} from "./borrow_event_replay.mjs";
const expected={compilerGitSha:"a".repeat(40),sourceSha256:"b".repeat(64),case:"test",function:"main"};
const init=(owner)=>({op:"Init",owner,copy:false,send:false}),read=owner=>({op:"Read",owner}),move=(from,into)=>({op:"Move",from,into}),drop=owner=>({op:"Drop",owner}),borrow=(owner,loan,kind)=>({op:"Borrow",owner,loan,kind}),end=loan=>({op:"EndBorrow",loan}),ret={op:"Return"};
function fixture(blocks){let n=0;const graph=blocks.map(([id,ops,successors])=>({id,successors,instructions:ops.map(op=>({instructionId:++n,sourceNodeId:1048577,effect:op.op==="Return"?"Control":"Ownership",op}))}));return {schema:"atto-borrow-backend-report-v1",backend:"rs",compilerGitSha:expected.compilerGitSha,case:expected.case,function:expected.function,mir:{version:"atto-borrow-mir-v1",producer:{compilerGitSha:expected.compilerGitSha,sourceSha256:expected.sourceSha256,sourceUnitId:1,functionId:1},entry:0,expectedInstructionIds:Array.from({length:n},(_,i)=>i+1),blocks:graph}};}
const check=(got,want)=>{if(got!==want)throw Error(String(got)+" != "+want)};
const run=(ops,want)=>check(replayBorrowReceipt(fixture([[0,ops,[]]]),expected).verdict,want);
run([init(1),borrow(1,2,"Shared"),read(1),end(2),ret],"accept");
run([init(1),move(1,2),read(2),drop(2),ret],"accept");
run([init(1),borrow(1,2,"Mutable"),{op:"WriteThrough",owner:1,loan:2},end(2),ret],"accept");
run([init(1),move(1,2),read(1),ret],"reject");
run([init(1),borrow(1,2,"Mutable"),read(1),end(2),ret],"reject");
run([init(1),borrow(1,2,"Shared"),borrow(1,3,"Mutable"),ret],"reject");
run([init(1),borrow(1,2,"Shared"),drop(1),ret],"reject");
run([init(1),drop(1),drop(1),ret],"reject");
run([init(1),borrow(1,2,"Shared"),ret],"reject");
run([init(1),{op:"DeepCopy",from:1,into:2,graphProven:true},ret],"inconclusive");
const diamond=fixture([[0,[init(1)],[1,2]],[1,[move(1,2)],[3]],[2,[],[3]],[3,[read(1),ret],[]]]);
check(replayBorrowReceipt(diamond,expected).verdict,"reject");
const loop=fixture([[0,[init(1)],[1]],[1,[read(1)],[1,2]],[2,[drop(1),ret],[]]]);
check(replayBorrowReceipt(loop,expected).verdict,"accept");
check(replayBorrowReceipt(loop,expected,1).verdict,"inconclusive");
const mutants=[
 d=>d.mir.producer.sourceSha256="c".repeat(64),d=>d.mir.producer.compilerGitSha="c".repeat(40),
 d=>d.mir.expectedInstructionIds.pop(),d=>d.mir.blocks[0].instructions[0].effect="Control",
 d=>d.mir.blocks[0].instructions[0].instructionId=2,d=>d.mir.blocks[0].successors=[99],
 d=>d.mir.blocks[0].instructions.pop(),d=>d.mir.blocks[0].instructions[0].op.copy="false"
];
for(const mutate of mutants){const d=fixture([[0,[init(1),ret],[]]]);mutate(d);let rejected=false;try{replayBorrowReceipt(d,expected)}catch{rejected=true}check(rejected,true)}
console.log(JSON.stringify({semantic_controls:13,malformed_controls:mutants.length}));
