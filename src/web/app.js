'use strict';
(()=>{const $=id=>document.getElementById(id);let token='',busy=false,connected=false;
const status=s=>{$('status').textContent=s;};
function controls(){$('sessions').disabled=busy||!connected;$('run').disabled=busy||!connected;$('connect').disabled=busy;}
async function post(path,value){
 const r=await fetch(path,{method:'POST',headers:{'Content-Type':'application/json','Authorization':'Bearer '+token},body:JSON.stringify(value),credentials:'omit',cache:'no-store',redirect:'error',signal:AbortSignal.timeout(10000)});
 if(r.status===403){connected=false;token='';status('Session rejected · reconnect');throw Error('Unauthorized');}
 if(!r.ok){let message='HTTP '+r.status;try{const v=await r.json();if(typeof v.error==='string')message=v.error;}catch(_){}throw Error(message);}
 return r.json();
}
$('sessions').addEventListener('click',async()=>{
 if(busy||!connected)return;
 busy=true;controls();
 try{
   const {data}=await post('/api/query',':sessions');
   $('clients').textContent=[data.server+' '+data.version+' · '+data.transport+' · '+data.sessions.length+' connected',
    ...data.sessions.map(c=>c.client+' '+c.version+'  |  PID '+c.pid+'  |  '+c.age_seconds+'s ago  |  auto-refresh '+(c.auto_refresh?'on':'off')+'  |  PR analysis '+(c.pr_analysis?'on':'off'))].join('\n');
 }catch(e){$('clients').textContent=e.message;}finally{busy=false;controls();}
});
async function connect(){$('clients').textContent='';if(busy)return;busy=true;connected=false;controls();$('result').textContent='';$('summary').textContent='';$('preset').replaceChildren();token=$('token').value;$('token').value='';
 try{const schema=await post('/api/schema',null);for(const e of schema.examples||[]){const o=document.createElement('option');o.value=e.query;o.textContent=e.label;$('preset').append(o);}if(schema.examples?.length)$('query').value=schema.examples[0].query;connected=true;status('Connected · read-only');}
 catch(e){token='';status('Connection failed: '+e.message);}finally{busy=false;controls();}
}
async function run(){if(busy||!connected)return;busy=true;controls();$('summary').textContent='';$('result').textContent='';
 try{const v=await post('/api/query',$('query').value);$('result').textContent=JSON.stringify(v.data,null,2);$('summary').textContent='Query completed (bounded response)';}
 catch(e){$('result').textContent='Query failed: '+e.message;}finally{busy=false;controls();}
}
$('connect').addEventListener('click',connect);$('run').addEventListener('click',run);$('preset').addEventListener('change',()=>{$('query').value=$('preset').value;});$('query').addEventListener('keydown',e=>{if((e.ctrlKey||e.metaKey)&&e.key==='Enter'){e.preventDefault();run();}});
})();