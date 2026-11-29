#!/bin/bash
# The Mac-only facts update patches rest on (docs/bunni-delta-updates-spec.md, Appendix C). Read-only apart from a temp
# folder. Every line it prints should end in True or valid; if probe 1 says False, release with --no-gzip-wrap.
#   scripts/fork_delta_probe.sh [ENGINE=runtime/runtime.tar.gz] [APP="/Applications/Recall (Bunni).app"]
set -euo pipefail
app=${2:-/Applications/Recall (Bunni).app}
engine=${1:-runtime/runtime.tar.gz}
[ -f "$engine" ] || engine=$app/Contents/Resources/runtime.tar.gz
[ -f "$engine" ] || { echo "No engine archive: pass one.";exit 1;}
scratch=$(mktemp -d);trap 'rm -rf "$scratch"' EXIT
flags=(-O -target arm64-apple-macos26.5 -parse-as-library)

echo "== 1. Does the system zlib reproduce $engine?"
/usr/bin/python3 - "$engine" <<'PY'
import sys, zlib, hashlib
raw = open(sys.argv[1], 'rb').read()
end = raw.index(b'\0', 10) + 1                      # FNAME only, as Recall writes it (flags 0x08)
tar = zlib.decompressobj(-15).decompress(raw[end:-8])
c = zlib.compressobj(3, zlib.DEFLATED, -15, 8, 0)
again = raw[:end] + c.compress(tar) + c.flush() + raw[-8:]
print('python zlib', zlib.ZLIB_RUNTIME_VERSION, hashlib.sha256(again).hexdigest() == hashlib.sha256(raw).hexdigest())
PY
cat > "$scratch/zlib.swift" <<'SWIFT'
import Foundation
import zlib

@main enum Probe {
    /// Raw deflate (level 3, memLevel 8, default strategy) or raw inflate of a whole buffer, as BunniDelta does it.
    static func run(_ input:[UInt8], deflating:Bool) -> [UInt8] {
        let z=UnsafeMutablePointer<z_stream>.allocate(capacity:1)
        z.initialize(to:z_stream())
        defer { z.deinitialize(count:1);z.deallocate() }
        let size=Int32(MemoryLayout<z_stream>.size)
        let begun=deflating ? deflateInit2_(z,3,Z_DEFLATED,-15,8,Z_DEFAULT_STRATEGY,ZLIB_VERSION,size) : inflateInit2_(z,-15,ZLIB_VERSION,size)
        precondition(begun == Z_OK)
        var out=[UInt8](), chunk=[UInt8](repeating:0,count:1<<20), source=input, status=Z_OK
        source.withUnsafeMutableBufferPointer { from in
            z.pointee.next_in=from.baseAddress;z.pointee.avail_in=uInt(from.count)
            repeat {
                chunk.withUnsafeMutableBufferPointer { to in
                    z.pointee.next_out=to.baseAddress;z.pointee.avail_out=uInt(to.count)
                    status=deflating ? deflate(z,Z_FINISH) : inflate(z,Z_NO_FLUSH)
                    out.append(contentsOf:to[0..<(to.count-Int(z.pointee.avail_out))])
                }
            } while status == Z_OK
        }
        precondition(status == Z_STREAM_END,"zlib status \(status)")
        _ = deflating ? deflateEnd(z) : inflateEnd(z)
        return out
    }
    static func main() throws {
        let raw=[UInt8](try Data(contentsOf:URL(fileURLWithPath:CommandLine.arguments[1])))
        var end=10
        while raw[end] != 0 { end+=1 }
        end+=1
        let tar=run(Array(raw[end..<(raw.count-8)]),deflating:false)
        let again=Array(raw[0..<end])+run(tar,deflating:true)+Array(raw[(raw.count-8)...])
        print("swift zlib",String(cString:zlibVersion()),again == raw ? "True" : "False")
    }
}
SWIFT
swiftc "${flags[@]}" -module-name Probe "$scratch/zlib.swift" -o "$scratch/zlib"
"$scratch/zlib" "$engine"

echo "== 2. Does Compression's LZMA round-trip through the stream API, and can Python's lzma read it?"
cat > "$scratch/lzma.swift" <<'SWIFT'
import Compression
import Foundation

@main enum Probe {
    static func main() throws {
        // 20 MB, half pseudo-random and half repeated text, so the encoder does real work both ways.
        var bytes=[UInt8](repeating:0,count:20<<20), state:UInt32=12345
        let text=Array("update patches for Bunni ".utf8)
        for i in 0..<bytes.count {
            if (i>>16)&1 == 0 { state=state&*1103515245&+12345;bytes[i]=UInt8(truncatingIfNeeded:state>>16) } else { bytes[i]=text[i%text.count] }
        }
        let input=Data(bytes)
        var packed=Data()
        let filter=try OutputFilter(.compress,using:.lzma) { if let piece=$0 { packed.append(piece) } }
        var at=0
        while at<input.count { let n=min(1<<20,input.count-at);try filter.write(input[at..<at+n]);at+=n }
        try filter.finalize()
        var index=0
        let reader=try InputFilter(.decompress,using:.lzma) { (length:Int) -> Data? in
            let n=min(length,packed.count-index)
            defer { index+=n }
            return n == 0 ? nil : packed.subdata(in:index..<index+n)
        }
        var back=Data()
        while let page=try reader.readData(ofLength:1<<20),!page.isEmpty { back.append(page) }
        print("swift lzma",packed.count,"bytes",back == input ? "True" : "False")
        try input.write(to:URL(fileURLWithPath:CommandLine.arguments[1]))
        try packed.write(to:URL(fileURLWithPath:CommandLine.arguments[2]))
    }
}
SWIFT
swiftc "${flags[@]}" -module-name Probe "$scratch/lzma.swift" -o "$scratch/lzma"
"$scratch/lzma" "$scratch/plain" "$scratch/packed"
/usr/bin/python3 - "$scratch/plain" "$scratch/packed" <<'PY'
import lzma, sys
try:
    print('python lzma reads it', lzma.decompress(open(sys.argv[2], 'rb').read()) == open(sys.argv[1], 'rb').read())
except lzma.LZMAError as error:
    print('python lzma reads it False', error)
PY
if command -v xz >/dev/null;then
    xz -dc < "$scratch/packed" | cmp -s - "$scratch/plain" && echo "xz reads it True" || echo "xz reads it False"
fi

echo "== 3. Does a cloned bundle pass the strict check?"
if [ -d "$app" ];then
    cp -c -R "$app" "$scratch/clone.app"
    xattr -cr "$scratch/clone.app"
    codesign --verify --deep --strict "$scratch/clone.app" && echo "clone valid"
    echo "Attributes of the installed app:"
    xattr -lr "$app" | head
else
    echo "No app at $app: pass one."
fi
