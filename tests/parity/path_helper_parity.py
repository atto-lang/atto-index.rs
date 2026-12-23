"""Run isolated production Java/C++ path admission helpers, not full compilers.
Usage: python3 path_helper_parity.py LLVM_HEADER JAVA_SOURCE
Both inputs must come from independently pinned, authorized local checkouts.
"""
import hashlib
import itertools
from pathlib import Path
import subprocess
import sys
import tempfile
import unicodedata


def blob(data):
    return hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()


def oracle(data):
    try:
        s = data.decode('utf-8', 'strict')
    except UnicodeDecodeError:
        return False
    return (bool(s) and ':' not in s and '\\' not in s
            and not any(unicodedata.category(c) == 'Cc' for c in s)
            and all(p not in ('', '.', '..') for p in s.split('/')))


def run(header_path, java_path):
    header = Path(header_path).read_bytes()
    java = Path(java_path).read_bytes()
    text = java.decode('utf-8', 'strict')
    start = text.index('    public static boolean validUnitPath(String path) {')
    end = text.index('\n    }', start) + len('\n    }')
    method = text[start:end]
    print('LLVM header Git blob:', blob(header), flush=True)
    print('Java source Git blob:', blob(java), flush=True)
    print('Java extracted method SHA-256:', hashlib.sha256(method.encode()).hexdigest(), flush=True)
    parts = ['', 'a', '.', '..', 'a/b', 'é', '中', '😀', 'a\\b', 'a:b', 'a\x85b', 'a\x00b', 'a\u2028b', 'a\u200db']
    rows = [('p'+chr(c)+'q.atto').encode() for c in range(0x110000) if not 0xd800 <= c <= 0xdfff]
    rows += [bytes([a,b]) for a,b in itertools.product(range(256), repeat=2)]
    rows += ['/'.join(p).encode() for p in itertools.product(parts, repeat=3)]
    rows += [b'', b'a', b'/', b'.', b'..', b'a/', b'/a']
    payload = ('\n'.join(x.hex() for x in rows)+'\n').encode()
    expected = bytes(49 if oracle(x) else 48 for x in rows)
    with tempfile.TemporaryDirectory(prefix='atto-helper-parity-') as tmp:
        root = Path(tmp)
        (root/'IndexUnitPathV1.hpp').write_bytes(header)
        (root/'probe.cpp').write_text('''#include "IndexUnitPathV1.hpp"
#include <iostream>
using oreslang::index_facts_v1::logical_unit;
int main(){std::string hex; while(std::getline(std::cin,hex)){std::string s; for(size_t i=0;i<hex.size();i+=2)s+=char(std::stoi(hex.substr(i,2),nullptr,16)); std::cout<<(logical_unit(s)?'1':'0');} }
''')
        (root/'Probe.java').write_text('''import java.io.*; import java.nio.charset.*; import java.util.HexFormat; public class Probe {
'''+method+'''
 public static void main(String[] args) throws Exception {var reader=new BufferedReader(new InputStreamReader(System.in,StandardCharsets.US_ASCII)); String line; var dec=StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT); var out=new StringBuilder(); while((line=reader.readLine())!=null){try {String s=dec.decode(java.nio.ByteBuffer.wrap(HexFormat.of().parseHex(line))).toString();out.append(validUnitPath(s)?'1':'0');}catch(CharacterCodingException e){out.append('0');}} System.out.print(out);}
}
''')
        subprocess.run(['g++','-std=c++17','-O2','-Wall','-Wextra','-Werror','probe.cpp','-o','cpp-probe'],cwd=root,check=True,timeout=60)
        subprocess.run(['javac','Probe.java'],cwd=root,check=True,timeout=60)
        for cmd in [['./cpp-probe'],['java','Probe']]:
            result = subprocess.run(cmd,cwd=root,input=payload,capture_output=True,check=True,timeout=60)
            if result.stdout != expected:
                raise RuntimeError(f'{cmd}: path contract mismatch; got {len(result.stdout)} decisions, expected {len(expected)}')
            print(f'{cmd[0]}: {len(rows)}/{len(rows)} path decisions match oracle')


if __name__ == '__main__':
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    run(*sys.argv[1:])
