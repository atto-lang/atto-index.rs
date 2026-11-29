"""Independent finite reference for bounded integer rank fusion and token hashing.
This is not execution of the production Rust module."""
import collections
import hashlib
import itertools
import re

def fuse(channels, k=100):
    scores = collections.defaultdict(int)
    counts = collections.Counter()
    for channel in channels:
        if len(set(channel)) != len(channel):
            raise ValueError("duplicate")
        for i, key in enumerate(channel):
            scores[key] += 1000000 // (61+i)
            counts[key] += 1
    return sorted(((x,scores[x],counts[x]) for x in scores),key=lambda e:(-e[1],e[0]))[:k]

def embed(data, dimensions):
    counts = [0]*dimensions
    for token in re.findall(rb"[A-Za-z0-9]+",data):
        counts[int.from_bytes(hashlib.sha256(token.lower()).digest()[:4],"big")%dimensions] += 1
    if not sum(counts):
        raise ValueError("no token")
    return counts

def require(value):
    if not value:
        raise RuntimeError("reference invariant failed")

def main():
    channels = [p for n in range(4) for p in itertools.permutations("abc",n)]
    histories = 0
    for a,b,c in itertools.product(channels,repeat=3):
        result = fuse((a,b,c))
        require(result == fuse((c,a,b)))
        require(len(result) == len(set(a+b+c)))
        require(len({row[0] for row in result}) == len(result))
        require(all(v == sum(1000000//(61+ch.index(key)) for ch in (a,b,c) if key in ch)
                    and count == sum(key in ch for ch in (a,b,c)) for key,v,count in result))
        require(fuse((a,b,c),1) == result[:1])
        histories += 1
    tokens = 0
    for dimensions in (1,2,7,128,4096):
        for words in itertools.product((b"actor",b"heap",b"guard",b"ABC"),repeat=4):
            result = embed(b"_".join(words),dimensions)
            require(result == embed(b" ".join(w.upper() for w in reversed(words)),dimensions))
            require(sum(result) == 4)
            tokens += 1
    require(all(1000000//a >= 1000000//(a+1) for a in range(61,1060)))
    require(histories == 4096 and tokens == 1280)
    print(f"{histories} rank histories, {tokens} token cases, 999 adjacent ranks")

if __name__ == "__main__":
    main()
