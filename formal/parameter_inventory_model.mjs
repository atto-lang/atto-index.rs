// Finite independent oracle for ordered parameter inventory admission.
function inventoryModel(){
  let checked=0,admitted=0;
  const roles=['param','local','unknown'],indices=[null,0,1,2,3],names=['a','b'];
  const candidates=roles.flatMap(role=>indices.flatMap(index=>names.map(name=>({role,index,name}))));
  for(let arity=0;arity<=3;arity++){
    function visit(rows,remaining){
      let seen=new Set(),n=new Set(),good=true;
      for(const r of rows){
        if(r.role==='param'){if(!Number.isInteger(r.index)||r.index<0||r.index>=arity||seen.has(r.index)||n.has(r.name)){good=false;break;}seen.add(r.index);n.add(r.name);}
        else if(r.role!=='local'||r.index!==null){good=false;break;}
      }
      good=good&&seen.size===arity;
      const params=rows.filter(r=>r.role==='param');
      const oracle=rows.every(r=>r.role==='param'||r.role==='local'&&r.index===null)&&params.length===arity
        &&Array.from({length:arity},(_,i)=>params.filter(r=>r.index===i).length===1).every(Boolean)
        &&params.every((r,i)=>params.findIndex(s=>s.name===r.name)===i);
      if(good!==oracle)throw Error(JSON.stringify({arity,rows,good,oracle}));
      checked++;admitted+=Number(good);
      if(remaining)for(const r of candidates)visit([...rows,r],remaining-1);
    }
    visit([],3);
  }
  return {checked,admitted,rejected:checked-admitted};
}
console.log(JSON.stringify(inventoryModel()));
