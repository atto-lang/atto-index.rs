"""Run exact JS, LLVM and optional Java logical-path helpers against a Python UTF-8 oracle.
Trusted local toolchain files only; no downloads, compiler or guest parity claim.
Usage: python3 unit_path_differential.py LLVM_HEADER JS_MODULE [JAVA_SOURCE]
"""
import hashlib
import itertools
import json
import os
import pathlib
import subprocess
import sys
import tempfile

CPP = r'''
#include "IndexUnitPathV1.hpp"
#include <iostream>
#include <string>
using oreslang::index_facts_v1::logical_unit;
static std::string bytes(const std::string& hex) {
    std::string result;
    for (size_t i=0;i<hex.size();i+=2)
        result+=static_cast<char>(std::stoul(hex.substr(i,2),nullptr,16));
    return result;
}
int main(){
    std::string line;
    while(std::getline(std::cin,line))std::cout.put(logical_unit(bytes(line))?'1':'0');
}
'''
JS = r'''
import {readFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
const {validIndexUnitPath}=await import(pathToFileURL(process.argv[2]).href);
const decoder=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true});
let result='';
for(const line of readFileSync(0,'ascii').split('\n').slice(0,-1)){
  try {result+=validIndexUnitPath(decoder.decode(Buffer.from(line,'hex')))?'1':'0';}
  catch {result+='0';}
}
process.stdout.write(result);
'''

JAVA = r'''
import java.io.*;
import java.nio.*;
import java.nio.charset.*;
import java.util.HexFormat;
public class Driver {
    // METHOD
    public static void main(String[] args) throws Exception {
        var reader = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.US_ASCII));
        var decoder = StandardCharsets.UTF_8.newDecoder();
        var out = new BufferedOutputStream(System.out);
        for (String line; (line=reader.readLine())!=null;) {
            boolean valid=false;
            try {
                String s=decoder.decode(ByteBuffer.wrap(HexFormat.of().parseHex(line))).toString();
                valid=validUnitPath(s);
            } catch (CharacterCodingException ignored) {}
            out.write(valid?'1':'0');
        }
        out.flush();
    }
}
'''

def java_method(source):
    # The isolated method has no nested braced blocks in the current producer.
    start=source.index('public static boolean validUnitPath(String path) {')
    end=source.index('\n    }',start)+len('\n    }')
    method=source[start:end]
    if method.count('{')!=1 or method.count('}')!=1:
        raise ValueError('review changed Java helper extraction')
    return method

def reference(raw):
    try: s=raw.decode('utf-8','strict')
    except UnicodeError: return False
    return bool(s) and not any(ord(c)<32 or 127<=ord(c)<=159 or c in ':\\' for c in s) and all(p not in ('','.','..') for p in s.split('/'))

def main():
    paths = [pathlib.Path(p).resolve(strict=True) for p in sys.argv[1:]]
    if len(paths) not in (2,3): raise ValueError("expected LLVM_HEADER JS_MODULE [JAVA_SOURCE]")
    header, module = paths[:2]
    before = [hashlib.sha256(p.read_bytes()).hexdigest() for p in paths]
    parts = ['', '.', '..', 'a', 'é', 'a b', 'a"b', 'a:b', 'a\\b', '\x00', '🙂']
    raw = [b'src/x'+chr(cp).encode('utf-8','surrogatepass')+b'y.atto' for cp in range(0x110000)]
    raw.extend(b'src/x'+bytes((a,b))+b'y.atto' for a,b in itertools.product(range(256),repeat=2))
    raw.extend('/'.join(p).encode() for p in itertools.product(parts,repeat=3))
    raw.extend((c*n+'.atto').encode() for c in ('a','é','漢','🙂') for n in (250,255,256,511,512,1024,1030))
    raw.extend([b'',b'\xef\xbb\xbf',b'a\r\nb',b'abc',b'a.ores'])
    payload=b''.join(p.hex().encode()+b'\n' for p in raw)
    expected=bytes(49 if reference(p) else 48 for p in raw)
    with tempfile.TemporaryDirectory(prefix='atto-path-parity-') as tmp:
        root=pathlib.Path(tmp)
        (root/'IndexUnitPathV1.hpp').write_bytes(header.read_bytes())
        (root/'driver.cpp').write_text(CPP)
        (root/'driver.mjs').write_text(JS)
        env=dict(os.environ)
        subprocess.run([env.get('CXX','g++'),'-std=c++17','-O2','-Wall','-Wextra','-Werror',str(root/'driver.cpp'),'-o',str(root/'driver')],check=True,timeout=60)
        cpp=subprocess.run([str(root/'driver')],input=payload,capture_output=True,check=True,timeout=60).stdout
        js=subprocess.run([env.get('NODE','node'),str(root/'driver.mjs'),str(module)],input=payload,capture_output=True,check=True,timeout=60).stdout
        results=[('LLVM helper',cpp),('JS helper',js)]
        if len(paths)==3:
            method=java_method(paths[2].read_text())
            (root/'Driver.java').write_text(JAVA.replace('// METHOD',method))
            subprocess.run([env.get('JAVAC','javac'),str(root/'Driver.java')],check=True,timeout=60)
            java=subprocess.run([env.get('JAVA','java'),'-cp',str(root),'Driver'],input=payload,capture_output=True,check=True,timeout=60).stdout
            results.append(('Java helper',java))
    for name,observed in results:
        if len(observed)!=len(expected) or observed!=expected:
            i=next((i for i,(a,b) in enumerate(zip(observed,expected)) if a!=b),min(len(observed),len(expected)))
            raise RuntimeError(f'{name}: mismatch at {i}')
    if before!=[hashlib.sha256(p.read_bytes()).hexdigest() for p in paths]: raise RuntimeError('helper changed')
    print(json.dumps({'cases':len(raw),'mismatches':0,'output_sha256':hashlib.sha256(expected).hexdigest(),'llvm_header_sha256':before[0],'js_module_sha256':before[1],'java_method_sha256':hashlib.sha256(method.encode()).hexdigest() if len(paths)==3 else None,'java_source_sha256':before[2] if len(paths)==3 else None,'scope':'isolated helpers, not compiler or guest parity'}))

if __name__=='__main__': main()
