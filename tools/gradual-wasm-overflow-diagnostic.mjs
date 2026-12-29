// Diagnostic inventory only: not an LLVM verifier or admission predicate.
export function summarizeOverflowIr(ir){
 if(typeof ir!=='string'||ir.length>2*1024*1024)throw Error('diagnostic IR budget');
 const functions=[];
 for(const m of ir.matchAll(/^define[ \t]+[^\n@]*@([A-Za-z_.$][A-Za-z_0-9.$]*)\([^\n]*\)[^\n{]*\{[^\n]*\n([\s\S]*?)^\}[ \t]*$/gm)){
  const body=m[2];
  const counts={sadd:0,ssub:0,smul:0};
  for(const op of body.matchAll(/\bcall\s+\{\s*i64\s*,\s*i1\s*\}\s+@llvm\.(sadd|ssub|smul)\.with\.overflow\.i64\s*\(/g))counts[op[1]]++;
  functions.push({name:m[1],intrinsics:counts,
   direct_calls:[...new Set([...body.matchAll(/\bcall\b[^\n@]*@([A-Za-z_.$][A-Za-z_0-9.$]*)\s*\(/g)].map(x=>x[1]))].sort(),
   traps:[...body.matchAll(/\bcall\s+void\s+@llvm\.trap\s*\(/g)].length});
 }
 return {diagnostic_only:true,functions};
}
