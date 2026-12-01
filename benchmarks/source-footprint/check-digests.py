"""Compare the source from two revisions against independent SHA-256 vectors."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import struct
import subprocess

def main():
    cli = argparse.ArgumentParser()
    for name in ("old","new","artifacts"):
        cli.add_argument("--"+name,type=Path,required=True)
    args=cli.parse_args()
    out=args.artifacts.resolve()
    out.mkdir(exist_ok=False)
    rng=random.Random(763)
    lengths=list(range(260))+[511,512,513,1023,1024,1025,65535,65536,65537,1_000_000]
    cases=[rng.randbytes(n) for n in lengths]
    cases.extend(rng.randbytes(rng.randrange(8193)) for _ in range(512))
    packed=b"".join(struct.pack(">I",len(blob))+blob for blob in cases)
    (out/"cases.bin").write_bytes(packed)
    expected="".join(hashlib.sha256(blob).hexdigest()+"\n" for blob in cases).encode()
    (out/"expected.txt").write_bytes(expected)
    for label,root in (("old",args.old),("new",args.new)):
        pkg=out/label
        (pkg/"src").mkdir(parents=True)
        (pkg/"Cargo.toml").write_text('[package]\nname="check_digest_'+label+'"\nversion="0.0.0"\nedition="2024"\n[dependencies]\nsha2={version="=0.11.1",default-features=false}\n')
        source=(root/"src/ids/sha256.rs").resolve()
        (pkg/"src/main.rs").write_text('#[path='+json.dumps(str(source))+'] mod implementation;\n'+'''
use std::io::{self, Read};
fn main() {
    let mut cases = Vec::new();
    io::stdin().read_to_end(&mut cases).unwrap();
    let mut bytes = cases.as_slice();
    while !bytes.is_empty() {
        let (size, rest) = bytes.split_at(4);
        let n = u32::from_be_bytes(size.try_into().unwrap()) as usize;
        let (input, next) = rest.split_at(n);
        println!("{}", implementation::hex(&implementation::digest(input)));
        bytes = next;
    }
}
''')
        execution=subprocess.run(["cargo","run","--release","--offline","--manifest-path",str(pkg/"Cargo.toml")],
                                 env=dict(os.environ,CARGO_TARGET_DIR=str(out/"target")),
                                 input=packed,capture_output=True)
        (out/(label+".log")).write_bytes(execution.stderr)
        execution.check_returncode()
        (out/(label+".txt")).write_bytes(execution.stdout)
        if execution.stdout != expected:
            raise SystemExit(label+" differs from SHA-256")
    print(json.dumps(dict(cases=len(cases),input_bytes=len(packed),input_sha=hashlib.sha256(packed).hexdigest(),
                          output_sha=hashlib.sha256(expected).hexdigest())))
if __name__=="__main__":
    main()
