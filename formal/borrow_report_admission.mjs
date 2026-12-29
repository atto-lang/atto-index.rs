// Strict envelope for the existing structured-cfg-v1 diagnostic replay.
// Acceptance is confined to recorded events, never a compiler certificate.
import {replayBorrowReceipt} from './borrow_event_replay.mjs';
const note='atto-source.rs borrow_export structured-cfg-v1; census = event stream (not independent)';
const exact=(o,ks)=>o&&typeof o==='object'&&!Array.isArray(o)&&Object.keys(o).length===ks.length&&ks.every(k=>Object.hasOwn(o,k));
const req=(p,m)=>{if(!p)throw Error('borrow report: '+m)};
export function admitBorrowReport(record,expected,limit=20000){
 req(expected&&typeof expected.sourcePath==='string'&&expected.sourcePath.length>0&&typeof expected.case==='string'&&expected.case.length>0&&typeof expected.function==='string'&&expected.function.length>0&&/^[0-9a-f]{40}$/.test(expected.compilerGitSha)&&/^[0-9a-f]{64}$/.test(expected.sourceSha256),'external identity');
 req(record&&typeof record==='object','record');
 const hasMir=Object.hasOwn(record,'mir'),hasUnavailable=Object.hasOwn(record,'mirUnavailable');
 req(hasMir!==hasUnavailable,'exclusive graph availability');
 req(exact(record,['schema','backend','compilerGitSha','sourcePath','case','function','local','note',hasMir?'mir':'mirUnavailable']),'envelope');
 req(record.schema==='atto-borrow-backend-report-v1'&&record.backend==='rs'&&record.compilerGitSha===expected.compilerGitSha&&record.sourcePath===expected.sourcePath&&record.case===expected.case&&record.function===expected.function,'record identity');
 const local=record.local,accepted=local?.verdict==='accept',rejected=local?.verdict==='reject';
 req(accepted?exact(local,['verdict','code'])&&local.code===null:rejected&&exact(local,['verdict','code','message'])&&typeof local.code==='string'&&/^E_[A-Z0-9_]+$/.test(local.code)&&typeof local.message==='string','local verdict');
 const prefix=record.note===note+'; prefix-at-local-error';
 req(record.note===note||prefix,'profile');
 req(!prefix||rejected&&hasMir,'rejected prefix scope');
 req(!rejected||!hasMir||prefix,'rejected graph must be marked prefix');
 const base={local:local.verdict,code:local.code,prefix,evidence:'recorded_events_only',check_elision:false};
 if(hasUnavailable){
  req(typeof record.mirUnavailable==='string'&&record.mirUnavailable.length>0&&record.mirUnavailable.length<=4096,'unavailable reason');
  return {...base,status:'GRAPH_UNAVAILABLE',source_bound:false,reason:record.mirUnavailable};
 }
 req(record.mir&&typeof record.mir==='object'&&!Array.isArray(record.mir),'graph');
 const replay=replayBorrowReceipt(record,expected,limit);
 const status=replay.verdict==='inconclusive'?'REPLAY_INCONCLUSIVE':
  accepted?(replay.verdict==='accept'?'RECORDED_EVENTS_AGREE_ACCEPT':'REPLAY_DISAGREEMENT'):
  replay.verdict==='reject'?'DIAGNOSTIC_PREFIX_AGREE_REJECT':'REPLAY_DISAGREEMENT';
 return {...base,status,source_bound:true,replay};
}
