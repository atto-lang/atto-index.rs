// Independent finite-width refinement of the LLVM checked-intrinsic abstraction.
// The implementation uses bit-vector sign rules; the oracle uses integers.
function verify(){
 let pairs=0,ops=0,overflow=0,negations=0,mutants={};
 const test=(w,a,b,kind)=>{
  const W=BigInt(w),mod=1n<<W,mask=mod-1n,sign=mod>>1n;
  const signed=x=>x&sign?x-mod:x,sa=signed(a),sb=signed(b);
  const raw=kind==="add"?a+b:kind==="sub"?a-b:sa*sb;
  const low=raw&mask;
  const signA=(a&sign)!==0n,signB=(b&sign)!==0n,signR=(low&sign)!==0n;
  let flag;
  if(kind==="add")flag=signA===signB&&signA!==signR;
  else if(kind==="sub")flag=signA!==signB&&signA!==signR;
  else{
   // Full signed double-width product; fit iff upper bits are the sign extension.
   const doubleMask=(mod*mod)-1n,bits=raw&doubleMask,upper=bits>>W;
   flag=upper!==(signR?mask:0n);
  }
  const exact=kind==="add"?sa+sb:kind==="sub"?sa-sb:sa*sb;
  const want=exact < -sign||exact>=sign;
  if(flag!==want||signed(low)!==((exact+sign)&mask)-sign||(!flag&&signed(low)!==exact))throw Error("refinement disagreement");
  if(flag)overflow++;
  ops++;
  const witness={width:w,a:sa.toString(),b:sb.toString(),kind,overflow:flag};
  if(flag&&!mutants.ignore_flag)mutants.ignore_flag=witness;
  if(!flag&&!mutants.invert_flag)mutants.invert_flag=witness;
  if(kind==="sub"&&!flag&&sa!==sb&&((b-a)&mask)!==low&&!mutants.reverse_operands)mutants.reverse_operands=witness;
  if(kind==="mul"&&flag&&signR===signA&&!mutants.sign_only_multiply)mutants.sign_only_multiply=witness;
 };
 for(let w=2;w<=8;w++){
  const size=1n<<BigInt(w);
  for(let a=0n;a<size;a++)for(let b=0n;b<size;b++){
   pairs++;for(const k of ["add","sub","mul"])test(w,a,b,k);
   if(a===0n){test(w,a,b,"sub");negations++}
  }
 }
 // Signed i64 boundaries and distinct operand order, not exhaustive 64-bit.
 const M=1n<<63n,mask=(M<<1n)-1n;
 const boundary=[-M,-M+1n,-M/2n,-43n,-2n,-1n,0n,1n,2n,43n,M/2n,M-2n,M-1n];
 let boundaryCases=0;
 for(const a of boundary)for(const b of boundary)for(const k of ["add","sub","mul"]){test(64,a&mask,b&mask,k);boundaryCases++}
 if(Object.keys(mutants).length!==4)throw Error("missing mutation witness");
 return {exhaustive_operand_pairs:pairs,total_operations:ops,negations, i64_boundary_cases:boundaryCases,overflow_cases:overflow,mutants};
}
console.log(JSON.stringify(verify()));
