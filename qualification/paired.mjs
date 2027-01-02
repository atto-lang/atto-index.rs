// Standalone, offline after model download. Only synthetic qualification data.
import fs from 'node:fs';
import assert from 'node:assert/strict';
import {AutoTokenizer,AutoModelForCausalLM} from '@huggingface/transformers';
const name='onnx-community/SmolLM2-135M-Instruct-ONNX';
const revision='b8a5c0f183b78c55955a5364f610c36668b5e681';
const tok=await AutoTokenizer.from_pretrained(name,{revision});
const model=await AutoModelForCausalLM.from_pretrained(name,{revision,dtype:'q8',device:'cpu',
    session_options:{intraOpNumThreads:3,interOpNumThreads:1}});
const labels=['A','B','C','D'];
const ids=labels.map(s=>{
  const token=tok.encode(' '+s,{add_special_tokens:false});
  assert.equal(token.length,1);
  return token[0];
});
const cases=JSON.parse(fs.readFileSync(process.argv[2]));
assert.equal(cases.length,120);
const fixed={4:['ready','ok','retry'],5:['blocking','io','throws'],6:[1,2,3],
             7:['BORROWED_FROM','MOVED_FROM','ALIASES'],11:['capacity','ordering','liveness']};
const rows=[];
const totals={raw:{correct:0,tokens:0},indexed:{correct:0,tokens:0}};
for (const [i,c] of cases.entries()){
  const k=i%12;
  const d=fixed[k]??[1,3,6].map(x=>cases[(i+12*x)%120].expected);
  const options=[...d];
  // Balance across domains and templates. Both arms always get the same choices.
  const answer=(Math.floor(i/12)+k*3)%4;
  options.splice(answer,0,c.expected);
  assert.equal(new Set(options).size,4);
  const row={id:c.id,answer:labels[answer]};
  for (const [arm,context] of [['raw',c.baseline],['indexed',c.result]]){
    const prompt=['Use the evidence to answer the question. Choose A, B, C or D.',
      'Evidence '+JSON.stringify(context),'Input '+JSON.stringify(c.arguments),
      c.question,...options.map((v,j)=>labels[j]+'. '+v)].join('\n');
    const formatted=tok.apply_chat_template([{role:'user',content:prompt}],{tokenize:false,add_generation_prompt:true})+'Answer:';
    const inputs=tok(formatted,{add_special_tokens:false});
    const tokens=inputs.input_ids.dims[1];
    assert.ok(tokens<8192);
    const out=await model(inputs);
    const logits=out.logits;
    const vocab=logits.dims.at(-1);
    const scores=ids.map(id=>Number(logits.data[logits.data.length-vocab+id]));
    assert.ok(scores.every(Number.isFinite));
    const choice=scores.indexOf(Math.max(...scores));
    row[arm]={choice:labels[choice],tokens};
    totals[arm].tokens+=tokens;
    totals[arm].correct+=Number(choice===answer);
    for (const t of Object.values(out)) t?.dispose?.();
  }
  rows.push(row);
  if(rows.length%12===0) console.log('Paired cases',rows.length);
}
const summary={name,revision,dtype:'q8',method:'paired forced choice',cases:rows.length,...totals};
console.log('ATTO_PILOT '+JSON.stringify(summary));
if(process.argv[3]) fs.writeFileSync(process.argv[3],JSON.stringify({summary,rows}));
await model.dispose();
