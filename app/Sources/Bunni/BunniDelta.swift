import Compression
import CryptoKit
import Darwin
import Foundation
import zlib

// Bunni's update patches, format delta1 (docs/bunni-delta-updates-spec.md, sections 4 and 5.1): one file that turns one
// exact installed app into the next release's app. This file reads and applies one; it never touches the installed app
// (base files are only read) and builds the new bundle in a fresh folder. Depends on no other app file. Everything is
// synchronous and blocking: callers run it off the main thread. scripts/fork_delta.py is the generator, and its own
// applier is the second implementation these two are checked against (tests/test_fork_delta.py).

/// Why a patch was not used: `code` names the reason for the log (spec 5.6), `at` a path or a short token ("" when none).
struct BunniDeltaError: Error, Equatable {
    let code: String
    let at: String
    init(code:String, at:String="") { self.code=code;self.at=at }
}

enum BunniDelta {
    static let format=1
    static let magic=Array("BUNNIDELTA1\n".utf8)
    static let headerLimit=4<<20
    static let entryLimit=20_000
    static let opsLimit:Int64=2<<30
    static let outputLimit:Int64=4<<30
    static let chunk=1<<20

    struct Header: Decodable, Equatable, Sendable {
        let format: Int
        let identifier: String
        let from: String
        let to: String
        let opsSize: Int64
        let outputSize: Int64
        let entries: [Entry]
    }
    struct Entry: Decodable, Equatable, Sendable {
        let path: String
        let type: String
        let target: String?
        let size: Int64?
        let sha256: String?
        let executable: Bool?
        let source: String?
        let base: Base?
        let gzip: Gzip?
    }
    struct Base: Decodable, Equatable, Sendable { let path: String; let size: Int64?; let sha256: String? }
    struct Gzip: Decodable, Equatable, Sendable {
        let header: String; let trailer: String
        let level: Int32; let memLevel: Int32; let strategy: Int32
        let rawSize: Int64; let baseRawSize: Int64
    }
    /// A parsed, validated patch. Opening reads only the header; its digest lets `build` check the file is unchanged.
    struct Patch: Sendable {
        let file: URL
        let header: Header
        let headerLength: Int
        let headerDigest: Data
    }

    static func failure(_ code:String, _ at:String="") -> BunniDeltaError { BunniDeltaError(code:code,at:at) }
    static func ioFailure(_ at:String, _ number:Int32=errno) -> BunniDeltaError {
        BunniDeltaError(code:number == ENOSPC ? "delta_no_space" : "delta_io_failed",at:"\(at):\(number)")
    }

    // MARK: header

    /// Checks the magic, decodes and validates the header (every rule of spec 4.3 and 4.6).
    static func open(_ file:URL) throws -> Patch {
        let reader=try Reader(file)
        let (header,length,digest)=try readHeader(reader,code:"delta_bad_header")
        return Patch(file:file,header:header,headerLength:length,headerDigest:digest)
    }
    private static func readHeader(_ reader:Reader, code:String) throws -> (Header,Int,Data) {
        let size=try reader.bytes(4,code:code)
        let length=Int(size[0])|Int(size[1])<<8|Int(size[2])<<16|Int(size[3])<<24
        guard (1...headerLimit).contains(length) else { throw failure("delta_bad_header","length") }
        let text=Data(try reader.bytes(length,code:code))
        struct Version: Decodable { let format: Int? }
        guard let version=try? JSONDecoder().decode(Version.self,from:text) else { throw failure("delta_bad_header","json") }
        guard version.format == format else { throw failure("delta_unsupported_format",version.format.map { String($0) } ?? "") }
        guard let header=try? JSONDecoder().decode(Header.self,from:text) else { throw failure("delta_bad_header","json") }
        try validate(header)
        return (header,length,Data(SHA256.hash(data:text)))
    }

    /// Printable ASCII, 1-1024 bytes, no empty, "." or ".." component, no backslash, first component "Contents".
    static func validPath(_ path:String) -> Bool {
        let bytes=Array(path.utf8)
        guard (1...1024).contains(bytes.count),bytes.allSatisfy({ (0x20...0x7e).contains($0) }),!bytes.contains(0x5c),bytes.first != 0x2f else { return false }
        let parts=path.split(separator:"/",omittingEmptySubsequences:false)
        return parts.first == "Contents" && parts.allSatisfy { !$0.isEmpty && $0 != "." && $0 != ".." }
    }
    /// Relative, not empty, no NUL, and its ".." never climbs above the .app folder from the link's own folder.
    static func validLink(_ path:String, _ target:String?) -> Bool {
        guard let target,!target.isEmpty,!target.utf8.contains(0),!target.hasPrefix("/") else { return false }
        var depth=path.split(separator:"/",omittingEmptySubsequences:false).count-1
        for part in target.split(separator:"/",omittingEmptySubsequences:false) {
            if part == ".." { depth-=1;if depth<0 { return false } } else if !part.isEmpty && part != "." { depth+=1 }
        }
        return true
    }
    static func isHex(_ text:String, count:ClosedRange<Int>) -> Bool {
        count.contains(text.utf8.count) && text.utf8.count%2 == 0 && text.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x66).contains($0) }
    }
    static func bytes(hex:String) -> [UInt8] {
        let digits=Array(hex.utf8).map { $0 <= 0x39 ? $0-0x30 : $0-0x61+10 }
        return stride(from:0,to:digits.count,by:2).map { digits[$0]<<4|digits[$0+1] }
    }

    static func validate(_ header:Header) throws {
        func bad(_ at:String) -> BunniDeltaError { failure("delta_bad_header",at) }
        guard header.format == format else { throw failure("delta_unsupported_format",String(header.format)) }
        guard !header.identifier.isEmpty,!header.from.isEmpty,!header.to.isEmpty else { throw bad("names") }
        guard (0...opsLimit).contains(header.opsSize),(0...outputLimit).contains(header.outputSize) else { throw bad("sizes") }
        guard (1...entryLimit).contains(header.entries.count) else { throw bad("entries") }
        var folders=Set<String>(), folded=Set<String>(), files=Set<String>()
        var previous:[UInt8]?=nil, total:Int64=0
        for (n,e) in header.entries.enumerated() {
            guard validPath(e.path) else { throw bad(String(n)) }
            let key=Array(e.path.utf8)
            if let previous,!previous.lexicographicallyPrecedes(key) { throw bad(e.path) }
            previous=key
            guard folded.insert(e.path.lowercased()).inserted else { throw bad(e.path) }
            if n == 0 {
                guard e.path == "Contents",e.type == "dir" else { throw bad(e.path) }
            } else {
                guard let slash=e.path.lastIndex(of:"/"),folders.contains(String(e.path[..<slash])) else { throw bad(e.path) }
            }
            switch e.type {
            case "dir": folders.insert(e.path)
            case "link": guard validLink(e.path,e.target) else { throw bad(e.path) }
            case "file":
                guard let size=e.size,(0...outputLimit).contains(size),let sha=e.sha256,sha.utf8.count == 64,isHex(sha,count:64...64) else { throw bad(e.path) }
                switch e.source ?? "" {
                case "keep": break
                case "patch": guard let base=e.base,base.size != nil,base.sha256 != nil else { throw bad(e.path) }
                case "new": guard e.base == nil else { throw bad(e.path) }
                default: throw bad(e.path)
                }
                if let base=e.base {
                    guard validPath(base.path) else { throw bad(e.path) }
                    if let size=base.size { guard (0...outputLimit).contains(size) else { throw bad(e.path) } }
                    if let sha=base.sha256 { guard isHex(sha,count:64...64) else { throw bad(e.path) } }
                }
                if let g=e.gzip {
                    guard e.source == "patch",isHex(g.header,count:20...2*headerLimit),g.header.hasPrefix("1f8b08"),isHex(g.trailer,count:16...16),
                          (1...9).contains(g.level),(1...9).contains(g.memLevel),(0...4).contains(g.strategy),
                          (0...outputLimit).contains(g.rawSize),(0...outputLimit).contains(g.baseRawSize) else { throw bad(e.path) }
                }
                total+=size
                guard total <= outputLimit else { throw bad("outputSize") }
                files.insert(e.path)
            default: throw bad(e.path)
            }
        }
        guard total == header.outputSize else { throw bad("outputSize") }
        guard files.contains("Contents/Info.plist"),files.contains("Contents/_CodeSignature/CodeResources") else { throw bad("required") }
    }

    // MARK: checks before building

    /// Bytes the build needs free: (on the app's volume, in the scratch folder).
    static func space(_ patch:Patch, cloning:Bool) -> (staged:Int64, scratch:Int64) {
        var staged:Int64=0, scratch:Int64=0
        for e in patch.header.entries where e.type == "file" {
            if e.source != "keep" || !cloning { staged+=e.size ?? 0 }
            if let g=e.gzip { scratch=max(scratch,g.baseRawSize) }
        }
        return (staged,scratch)
    }

    /// Every base file a `patch` entry names: a regular file (lstat, not a link) of the stated size and SHA-256. Every
    /// base file a `keep` entry names: a regular file of the stated size.
    static func checkBase(_ patch:Patch, base app:URL) throws {
        for e in patch.header.entries where e.type == "file" && e.source != "new" {
            let path=e.base?.path ?? e.path, file=app.appendingPathComponent(path)
            var info=stat()
            guard lstat(file.path,&info) == 0,info.st_mode & S_IFMT == S_IFREG else { throw failure("delta_base_mismatch",path) }
            let size=e.source == "patch" ? e.base?.size : (e.base?.size ?? e.size)
            guard Int64(info.st_size) == size else { throw failure("delta_base_mismatch",path) }
            if e.source == "patch" {
                guard (try? sha256(of:file)) == e.base?.sha256 else { throw failure("delta_base_mismatch",path) }
            }
        }
    }

    static func sha256(of file:URL) throws -> String {
        let handle=try FileHandle(forReadingFrom:file)
        defer { try? handle.close() }
        var hash=SHA256()
        while let piece=try handle.read(upToCount:4<<20),!piece.isEmpty { hash.update(data:piece) }
        return hex(hash.finalize())
    }
    static func hex<D:Sequence>(_ digest:D) -> String where D.Element == UInt8 { digest.map { String(format:"%02x",$0) }.joined() }

    // MARK: building

    /// Creates `staged` (which must not exist) as the complete target bundle. `scratch` is an empty folder this call may
    /// fill and empties again. `progress` gets 0...1 by output bytes. `stop` is polled at least every 1 MiB; when it
    /// returns true the call throws `delta_stopped`. `entry` hears the number of each entry as it starts (the harness).
    static func build(_ patch:Patch, base app:URL, staged:URL, scratch:URL,
                      progress:(Double) -> Void, stop:() -> Bool, entry:(Int) -> Void={ _ in }) throws {
        guard Darwin.mkdir(staged.path,0o755) == 0 else { throw ioFailure("staged") }
        do {
            try withoutActuallyEscaping(progress) { progress in
                try withoutActuallyEscaping(stop) { stop in
                    try withoutActuallyEscaping(entry) { entry in
                        try Builder(patch:patch,app:app,staged:staged,scratch:scratch,progress:progress,stop:stop,entry:entry).run()
                    }
                }
            }
            empty(scratch)
        } catch {
            try? FileManager.default.removeItem(at:staged)
            empty(scratch)
            throw error
        }
    }
    static func empty(_ folder:URL) {
        for item in (try? FileManager.default.contentsOfDirectory(at:folder,includingPropertiesForKeys:nil)) ?? [] { try? FileManager.default.removeItem(at:item) }
    }

    /// The decompressed payload of a patch file: LZMA (Compression's XZ) after the magic, read exactly, counted.
    final class Reader {
        private static let inputSize=64<<10, outputSize=1<<20
        private let handle:FileHandle
        private let stream:UnsafeMutablePointer<compression_stream>
        private let input:UnsafeMutablePointer<UInt8>
        private let output:UnsafeMutablePointer<UInt8>
        private var ready=false, eof=false, finished=false
        private var start=0, end=0
        /// Bytes handed out so far, and how many may be.
        private(set) var count:Int64=0
        var limit=Int64.max

        init(_ file:URL) throws {
            guard let handle=FileHandle(forReadingAtPath:file.path) else { throw BunniDelta.failure("delta_io_failed","patch") }
            self.handle=handle
            stream=UnsafeMutablePointer<compression_stream>.allocate(capacity:1)
            input=UnsafeMutablePointer<UInt8>.allocate(capacity:Reader.inputSize)
            output=UnsafeMutablePointer<UInt8>.allocate(capacity:Reader.outputSize)
            // From here on deinit runs on a throw: it destroys the stream only once it was made.
            guard compression_stream_init(stream,COMPRESSION_STREAM_DECODE,COMPRESSION_LZMA) == COMPRESSION_STATUS_OK else {
                throw BunniDelta.failure("delta_decode_failed","init")
            }
            ready=true
            stream.pointee.src_ptr=UnsafePointer(input);stream.pointee.src_size=0
            stream.pointee.dst_ptr=output;stream.pointee.dst_size=0
            let head=(try? handle.read(upToCount:BunniDelta.magic.count)) ?? nil
            guard let head,Array(head) == BunniDelta.magic else { throw BunniDelta.failure("delta_bad_header","magic") }
        }
        deinit {
            if ready { compression_stream_destroy(stream) }
            stream.deallocate();input.deallocate();output.deallocate()
            try? handle.close()
        }
        /// Decodes the next piece; false at the end of the stream.
        private func fill() throws -> Bool {
            if finished { return false }
            start=0;end=0
            while end == 0 {
                if stream.pointee.src_size == 0 && !eof {
                    let data:Data?
                    do { data=try handle.read(upToCount:Reader.inputSize) } catch { throw BunniDelta.failure("delta_io_failed","patch") }
                    if let data,!data.isEmpty {
                        data.copyBytes(to:input,count:data.count)
                        stream.pointee.src_ptr=UnsafePointer(input);stream.pointee.src_size=data.count
                    } else { eof=true }
                }
                stream.pointee.dst_ptr=output;stream.pointee.dst_size=Reader.outputSize
                let before=stream.pointee.src_size
                let status=compression_stream_process(stream,eof ? Int32(COMPRESSION_STREAM_FINALIZE.rawValue) : 0)
                end=Reader.outputSize-stream.pointee.dst_size
                if status == COMPRESSION_STATUS_END { finished=true;return end>0 }
                guard status == COMPRESSION_STATUS_OK else { throw BunniDelta.failure("delta_decode_failed","lzma") }
                // No input taken and nothing made: the stream is cut short.
                if end == 0 && stream.pointee.src_size == before && (eof || before == 0) { throw BunniDelta.failure("delta_decode_failed","cut") }
            }
            return true
        }
        /// Exactly `n` bytes into `target`; a short stream, or reading past `limit`, throws `code`.
        func read(_ target:UnsafeMutableRawPointer, _ n:Int, code:String) throws {
            guard n >= 0,count+Int64(n) <= limit else { throw BunniDelta.failure(code,"limit") }
            var done=0
            while done<n {
                if start == end { guard try fill() else { throw BunniDelta.failure(code,"short") } }
                let take=min(n-done,end-start)
                (target+done).copyMemory(from:output+start,byteCount:take)
                start+=take;done+=take
            }
            count+=Int64(n)
        }
        func bytes(_ n:Int, code:String) throws -> [UInt8] {
            var out=[UInt8](repeating:0,count:n)
            if n>0 { try out.withUnsafeMutableBytes { try read($0.baseAddress!,n,code:code) } }
            return out
        }
        /// True when the stream has ended here and nothing follows it in the file.
        func atEnd() throws -> Bool {
            if start != end { return false }
            if try fill() { return false }
            if stream.pointee.src_size != 0 { return false }
            let more=(try? handle.read(upToCount:1)) ?? nil
            return more?.isEmpty != false
        }
    }

    /// A new file in the staged bundle: created with O_EXCL|O_NOFOLLOW, every byte written hashed.
    final class Output {
        let fd:Int32
        let at:String
        private var hash=SHA256()
        private(set) var written:Int64=0
        private var isOpen=true
        init(_ path:String, at:String) throws {
            let fd=Darwin.open(path,O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW,0o644)
            guard fd >= 0 else { throw BunniDelta.ioFailure(at) }
            self.fd=fd;self.at=at
        }
        deinit { if isOpen { _ = Darwin.close(fd) } }
        func write(_ bytes:UnsafeRawPointer, _ n:Int) throws {
            guard n>0 else { return }
            hash.update(bufferPointer:UnsafeRawBufferPointer(start:bytes,count:n))
            var done=0
            while done<n {
                let wrote=Darwin.write(fd,bytes+done,n-done)
                if wrote<0 { if errno == EINTR { continue };throw BunniDelta.ioFailure(at) }
                done+=wrote
            }
            written+=Int64(n)
        }
        func write(_ bytes:[UInt8]) throws { try bytes.withUnsafeBytes { if let base=$0.baseAddress { try write(base,$0.count) } } }
        var digest:String { BunniDelta.hex(hash.finalize()) }
        func finish(sync:Bool) throws {
            if sync { guard Darwin.fsync(fd) == 0 else { throw BunniDelta.ioFailure(at) } }
            isOpen=false
            guard Darwin.close(fd) == 0 else { throw BunniDelta.ioFailure(at) }
        }
    }

    /// Raw deflate with the recorded parameters, into an Output.
    final class Deflater {
        private let z=UnsafeMutablePointer<z_stream>.allocate(capacity:1)
        private let buffer=UnsafeMutablePointer<UInt8>.allocate(capacity:BunniDelta.chunk)
        private var ready=false
        init(level:Int32, memLevel:Int32, strategy:Int32) throws {
            z.initialize(to:z_stream())
            ready=deflateInit2_(z,level,Z_DEFLATED,-15,memLevel,strategy,ZLIB_VERSION,Int32(MemoryLayout<z_stream>.size)) == Z_OK
            guard ready else { throw BunniDelta.failure("delta_gzip_mismatch","init") }
        }
        deinit {
            if ready { _ = deflateEnd(z) }
            z.deinitialize(count:1);z.deallocate();buffer.deallocate()
        }
        func feed(_ bytes:UnsafeRawPointer, _ n:Int, into out:Output) throws {
            z.pointee.next_in=UnsafeMutablePointer(mutating:bytes.assumingMemoryBound(to:Bytef.self))
            z.pointee.avail_in=uInt(n)
            repeat {
                z.pointee.next_out=buffer;z.pointee.avail_out=uInt(BunniDelta.chunk)
                let status=deflate(z,Z_NO_FLUSH)
                guard status == Z_OK || status == Z_BUF_ERROR else { throw BunniDelta.failure("delta_gzip_mismatch","deflate") }
                try out.write(UnsafeRawPointer(buffer),BunniDelta.chunk-Int(z.pointee.avail_out))
            } while z.pointee.avail_in>0 || z.pointee.avail_out == 0
        }
        func finish(into out:Output) throws {
            z.pointee.next_in=nil;z.pointee.avail_in=0
            var status:Int32
            repeat {
                z.pointee.next_out=buffer;z.pointee.avail_out=uInt(BunniDelta.chunk)
                status=deflate(z,Z_FINISH)
                guard status == Z_OK || status == Z_STREAM_END || status == Z_BUF_ERROR else { throw BunniDelta.failure("delta_gzip_mismatch","finish") }
                try out.write(UnsafeRawPointer(buffer),BunniDelta.chunk-Int(z.pointee.avail_out))
            } while status != Z_STREAM_END
        }
    }

    private final class Builder {
        let patch:Patch, app:URL, staged:URL, scratch:URL
        let progress:(Double) -> Void, stop:() -> Bool, entry:(Int) -> Void
        let reader:Reader
        let buffer:UnsafeMutablePointer<UInt8>
        var finished:Int64=0, current:Int64=0, currentTotal:Int64=1, currentSize:Int64=0, reported=0.0

        init(patch:Patch, app:URL, staged:URL, scratch:URL, progress:@escaping (Double) -> Void, stop:@escaping () -> Bool, entry:@escaping (Int) -> Void) throws {
            self.patch=patch;self.app=app;self.staged=staged;self.scratch=scratch
            self.progress=progress;self.stop=stop;self.entry=entry
            reader=try Reader(patch.file)
            buffer=UnsafeMutablePointer<UInt8>.allocate(capacity:BunniDelta.chunk)
        }
        deinit { buffer.deallocate() }

        func poll() throws { if stop() { throw BunniDelta.failure("delta_stopped") } }
        func advance(_ n:Int) {
            current+=Int64(n)
            let total=Double(max(patch.header.outputSize,1))
            let fraction=min(1,(Double(finished)+Double(currentSize)*Double(current)/Double(max(currentTotal,1)))/total)
            if fraction-reported >= 0.002 { reported=fraction;progress(fraction) }
        }

        func run() throws {
            // The header again: the same bytes `open` validated, so the file cannot have changed in between.
            reader.limit=Int64(4+patch.headerLength)+patch.header.opsSize
            let size=try reader.bytes(4,code:"delta_bad_ops")
            guard Int(size[0])|Int(size[1])<<8|Int(size[2])<<16|Int(size[3])<<24 == patch.headerLength,
                  Data(SHA256.hash(data:try reader.bytes(patch.headerLength,code:"delta_bad_ops"))) == patch.headerDigest else {
                throw BunniDelta.failure("delta_bad_header","changed")
            }
            for (n,e) in patch.header.entries.enumerated() {
                try poll()
                entry(n)
                let path=staged.appendingPathComponent(e.path).path
                switch e.type {
                case "dir":
                    guard Darwin.mkdir(path,0o755) == 0,Darwin.chmod(path,0o755) == 0 else { throw BunniDelta.ioFailure(e.path) }
                case "link":
                    guard Darwin.symlink(e.target ?? "",path) == 0 else { throw BunniDelta.ioFailure(e.path) }
                default:
                    currentSize=e.size ?? 0;current=0;currentTotal=e.gzip?.rawSize ?? currentSize
                    switch e.source ?? "" {
                    case "keep": try keep(e,path)
                    default: if e.gzip != nil { try rewrap(e,path) } else { try make(e,path) }
                    }
                    guard Darwin.chmod(path,e.executable == true ? 0o755 : 0o644) == 0 else { throw BunniDelta.ioFailure(e.path) }
                    finished+=currentSize;currentSize=0;current=0
                }
            }
            guard reader.count == reader.limit,try reader.atEnd() else { throw BunniDelta.failure("delta_bad_ops","trailing") }
            progress(1)
        }

        /// A file identical to a base file: cloned (or copied), its attributes removed, and checked.
        func keep(_ e:Entry, _ path:String) throws {
            let source=app.appendingPathComponent(e.base?.path ?? e.path).path
            if clonefile(source,path,UInt32(CLONE_NOFOLLOW)) != 0 { try copy(source,path,at:e.path) }
            BunniDelta.removeAttributes(path)
            // The new file itself, so a base changed after checkBase is caught here.
            let fd=Darwin.open(path,O_RDONLY|O_NOFOLLOW)
            guard fd >= 0 else { throw BunniDelta.ioFailure(e.path) }
            defer { _ = Darwin.close(fd) }
            var hash=SHA256(), total:Int64=0
            while true {
                try poll()
                let got=Darwin.read(fd,buffer,BunniDelta.chunk)
                if got<0 { if errno == EINTR { continue };throw BunniDelta.ioFailure(e.path) }
                if got == 0 { break }
                hash.update(bufferPointer:UnsafeRawBufferPointer(start:buffer,count:got))
                total+=Int64(got);advance(got)
            }
            guard total == e.size,BunniDelta.hex(hash.finalize()) == e.sha256 else { throw BunniDelta.failure("delta_base_mismatch",e.path) }
        }
        func copy(_ source:String, _ path:String, at:String) throws {
            let fd=Darwin.open(source,O_RDONLY|O_NOFOLLOW)
            guard fd >= 0 else { throw BunniDelta.failure("delta_base_mismatch",at) }
            defer { _ = Darwin.close(fd) }
            let out=try Output(path,at:at)
            while true {
                try poll()
                let got=Darwin.read(fd,buffer,BunniDelta.chunk)
                if got<0 { if errno == EINTR { continue };throw BunniDelta.ioFailure(at) }
                if got == 0 { break }
                try out.write(UnsafeRawPointer(buffer),got)
            }
            try out.finish(sync:true)
        }

        /// The base file of an entry, mapped read-only (an empty buffer for `new`).
        func withBase<T>(_ e:Entry, _ body:(UnsafeRawBufferPointer) throws -> T) throws -> T {
            guard e.source == "patch",let base=e.base else { return try body(UnsafeRawBufferPointer(start:nil,count:0)) }
            let data:Data
            do { data=try Data(contentsOf:app.appendingPathComponent(base.path),options:.alwaysMapped) } catch { throw BunniDelta.failure("delta_base_mismatch",base.path) }
            return try data.withUnsafeBytes { try body($0) }
        }

        /// A `new` or plain `patch` file.
        func make(_ e:Entry, _ path:String) throws {
            let out=try Output(path,at:e.path)
            try withBase(e) { base in
                try ops(base:base,size:e.size ?? 0,newOnly:e.source == "new",at:e.path) { try out.write($0,$1) }
            }
            guard out.written == e.size,out.digest == e.sha256 else { throw BunniDelta.failure("delta_output_mismatch",e.path) }
            try out.finish(sync:true)
        }

        /// A `patch` file with the gzip re-wrap: inflate the base to scratch, run the ops into zlib, wrap.
        func rewrap(_ e:Entry, _ path:String) throws {
            guard let g=e.gzip,let base=e.base else { throw BunniDelta.failure("delta_bad_header",e.path) }
            let raw=scratch.appendingPathComponent("base.raw")
            try? FileManager.default.removeItem(at:raw)
            defer { try? FileManager.default.removeItem(at:raw) }
            try inflateBase(app.appendingPathComponent(base.path),to:raw.path,size:g.baseRawSize,at:e.path)
            let data:Data
            do { data=try Data(contentsOf:raw,options:.alwaysMapped) } catch { throw BunniDelta.failure("delta_base_mismatch",e.path) }
            let out=try Output(path,at:e.path)
            let trailer=BunniDelta.bytes(hex:g.trailer)
            try out.write(BunniDelta.bytes(hex:g.header))
            let packer=try Deflater(level:g.level,memLevel:g.memLevel,strategy:g.strategy)
            var check=crc32(0,nil,0)
            try data.withUnsafeBytes { base in
                try ops(base:base,size:g.rawSize,newOnly:false,at:e.path) { bytes,n in
                    check=crc32(check,bytes.assumingMemoryBound(to:Bytef.self),uInt(n))
                    try packer.feed(bytes,n,into:out)
                }
            }
            try packer.finish(into:out)
            try out.write(trailer)
            // The trailer is the content's CRC-32 and length: when they differ the ops were wrong, not zlib.
            let crc=UInt32(trailer[0])|UInt32(trailer[1])<<8|UInt32(trailer[2])<<16|UInt32(trailer[3])<<24
            let length=UInt32(trailer[4])|UInt32(trailer[5])<<8|UInt32(trailer[6])<<16|UInt32(trailer[7])<<24
            guard UInt32(truncatingIfNeeded:check) == crc,UInt32(truncatingIfNeeded:g.rawSize) == length else {
                throw BunniDelta.failure("delta_output_mismatch",e.path)
            }
            guard out.written == e.size,out.digest == e.sha256 else { throw BunniDelta.failure("delta_gzip_mismatch",e.path) }
            try out.finish(sync:true)
        }
        /// The base archive's content: one gzip member reaching exactly to its end, `size` bytes.
        func inflateBase(_ source:URL, to path:String, size:Int64, at:String) throws {
            let data:Data
            do { data=try Data(contentsOf:source,options:.alwaysMapped) } catch { throw BunniDelta.failure("delta_base_mismatch",at) }
            let out=try Output(path,at:at)
            let z=UnsafeMutablePointer<z_stream>.allocate(capacity:1)
            z.initialize(to:z_stream())
            defer { z.deinitialize(count:1);z.deallocate() }
            guard inflateInit2_(z,15+16,ZLIB_VERSION,Int32(MemoryLayout<z_stream>.size)) == Z_OK else { throw BunniDelta.failure("delta_base_mismatch",at) }
            defer { _ = inflateEnd(z) }
            try data.withUnsafeBytes { (input:UnsafeRawBufferPointer) in
                guard let start=input.baseAddress,input.count>0 else { throw BunniDelta.failure("delta_base_mismatch",at) }
                var offset=0, status=Z_OK
                repeat {
                    try poll()
                    if z.pointee.avail_in == 0 && offset<input.count {
                        let n=min(BunniDelta.chunk,input.count-offset)
                        z.pointee.next_in=UnsafeMutablePointer(mutating:(start+offset).assumingMemoryBound(to:Bytef.self))
                        z.pointee.avail_in=uInt(n);offset+=n
                    }
                    z.pointee.next_out=buffer;z.pointee.avail_out=uInt(BunniDelta.chunk)
                    status=inflate(z,Z_NO_FLUSH)
                    guard status == Z_OK || status == Z_STREAM_END else { throw BunniDelta.failure("delta_base_mismatch",at) }
                    try out.write(UnsafeRawPointer(buffer),BunniDelta.chunk-Int(z.pointee.avail_out))
                    guard out.written <= size else { throw BunniDelta.failure("delta_base_mismatch",at) }
                } while status != Z_STREAM_END
                guard z.pointee.avail_in == 0,offset == input.count,out.written == size else { throw BunniDelta.failure("delta_base_mismatch",at) }
            }
            try out.finish(sync:false)
        }

        func number(_ bytes:[UInt8], _ at:Int) -> UInt64 {
            var value:UInt64=0
            for i in 0..<8 { value|=UInt64(bytes[at+i])<<(8*UInt64(i)) }
            return value
        }
        /// One entry's ops up to its END (spec 4.4); `sink` gets the output in pieces of at most 1 MiB.
        func ops(base:UnsafeRawBufferPointer, size:Int64, newOnly:Bool, at:String, sink:(UnsafeRawPointer,Int) throws -> Void) throws {
            var produced:Int64=0
            let baseCount=UInt64(base.count)
            while true {
                let op=try reader.bytes(1,code:"delta_bad_ops")[0]
                switch op {
                case 0:
                    guard produced == size else { throw BunniDelta.failure("delta_output_mismatch",at) }
                    return
                case 1, 2:
                    guard !newOnly else { throw BunniDelta.failure("delta_bad_ops",at) }
                    let fields=try reader.bytes(16,code:"delta_bad_ops")
                    let offset=number(fields,0), length=number(fields,8)
                    guard length >= 1,offset <= baseCount,length <= baseCount-offset,length <= UInt64(size-produced),let origin=base.baseAddress else {
                        throw BunniDelta.failure("delta_bad_ops",at)
                    }
                    let total=Int(length), first=Int(offset)
                    var done=0
                    while done<total {
                        try poll()
                        let n=min(BunniDelta.chunk,total-done)
                        let source=origin+first+done
                        if op == 1 {
                            try sink(source,n)
                        } else {
                            try reader.read(UnsafeMutableRawPointer(buffer),n,code:"delta_bad_ops")
                            let old=source.assumingMemoryBound(to:UInt8.self)
                            for i in 0..<n { buffer[i]=old[i] &+ buffer[i] }
                            try sink(UnsafeRawPointer(buffer),n)
                        }
                        done+=n;advance(n)
                    }
                    produced+=Int64(length)
                case 3:
                    let length=number(try reader.bytes(8,code:"delta_bad_ops"),0)
                    guard length >= 1,length <= UInt64(size-produced) else { throw BunniDelta.failure("delta_bad_ops",at) }
                    let total=Int(length)
                    var done=0
                    while done<total {
                        try poll()
                        let n=min(BunniDelta.chunk,total-done)
                        try reader.read(UnsafeMutableRawPointer(buffer),n,code:"delta_bad_ops")
                        try sink(UnsafeRawPointer(buffer),n)
                        done+=n;advance(n)
                    }
                    produced+=Int64(length)
                default:
                    throw BunniDelta.failure("delta_bad_ops",at)
                }
            }
        }
    }

    /// Every extended attribute of a new file, so a quarantine or Finder attribute on the installed copy cannot travel
    /// into the new bundle. Errors are ignored: com.apple.provenance cannot be removed and does no harm.
    static func removeAttributes(_ path:String) {
        let size=listxattr(path,nil,0,XATTR_NOFOLLOW)
        guard size>0 else { return }
        var names=[CChar](repeating:0,count:size)
        let got=listxattr(path,&names,size,XATTR_NOFOLLOW)
        guard got>0 else { return }
        var start=0
        for i in 0..<min(got,size) where names[i] == 0 {
            if i>start { names.withUnsafeBufferPointer { _ = removexattr(path,$0.baseAddress!+start,XATTR_NOFOLLOW) } }
            start=i+1
        }
    }
}
