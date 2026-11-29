import Compression
import CryptoKit
import Darwin
import Foundation
import zlib

// Update patches (app/Sources/Bunni/BunniDelta.swift, BunniUpdate.swift; docs/bunni-delta-updates-spec.md, 11.1).
// With no arguments: the golden vector, ops, rejected ops and headers, kept files, the gzip re-wrap, release offers,
// the install decisions and the resumable download, all in a scratch folder. With arguments it is the harness that
// tests/test_fork_delta.py and scripts/fork_delta_e2e.sh drive:
//   delta apply  BASE.app PATCH OUT.app                          BunniDelta.open + checkBase + build, no signature check
//   delta update APP PATCH DMG VERSION [stop-after-entries]      BunniUpdate.install over APP (PATCH "-" for none), with
//                                                                the real signature check and full path. Never /Applications.
@main struct BunniDeltaTests {
    // The payload (u32 length, header JSON, ops) of a patch scripts/fork_delta.py made from `goldenBase` to the golden
    // target. tests/test_fork_delta.py reads these same lines from this file.
    static let goldenPayload=[
        "df0700007b22666f726d6174223a312c226964656e746966696572223a226f72672e6578616d706c652e676f6c64656e222c2266726f6d223a22312e",
        "302d62756e6e69222c22746f223a22312e302d62756e6e692e32222c226f707353697a65223a3631312c226f757470757453697a65223a333836302c",
        "2267656e657261746f72223a22666f726b5f64656c74612e70792031222c22656e7472696573223a5b7b2270617468223a22436f6e74656e7473222c",
        "2274797065223a22646972227d2c7b2270617468223a22436f6e74656e74732f496e666f2e706c697374222c2274797065223a2266696c65222c2273",
        "697a65223a3231312c22736861323536223a223537343133633237633862653934366263663130373666313838316262636335663466343634383661",
        "3138646632663536386439386131303132316334366366222c22736f75726365223a227061746368222c2262617365223a7b2270617468223a22436f",
        "6e74656e74732f496e666f2e706c697374222c2273697a65223a3230392c22736861323536223a226134666437383732383539643434343938393864",
        "6166356436343038313232656430316662333239613261363639383537633333393061383136616162646661227d7d2c7b2270617468223a22436f6e",
        "74656e74732f4d61634f53222c2274797065223a22646972227d2c7b2270617468223a22436f6e74656e74732f4d61634f532f617070222c22747970",
        "65223a2266696c65222c2273697a65223a333035302c22736861323536223a2238373332393965393064633662306331386132623262613363626433",
        "623465323230656534373366336562393135633238383339393638623138633062353063222c2265786563757461626c65223a747275652c22736f75",
        "726365223a227061746368222c2262617365223a7b2270617468223a22436f6e74656e74732f4d61634f532f617070222c2273697a65223a33303030",
        "2c22736861323536223a2237323931353134643234393266643766663439653130626137646639356431396433316431393962383964373462636236",
        "326365626465653162633161343938227d7d2c7b2270617468223a22436f6e74656e74732f5265736f7572636573222c2274797065223a2264697222",
        "7d2c7b2270617468223a22436f6e74656e74732f5265736f75726365732f656d707479222c2274797065223a2266696c65222c2273697a65223a302c",
        "22736861323536223a226533623063343432393866633163313439616662663463383939366662393234323761653431653436343962393334636134",
        "3935393931623738353262383535222c22736f75726365223a226e6577227d2c7b2270617468223a22436f6e74656e74732f5265736f75726365732f",
        "6c696e6b222c2274797065223a226c696e6b222c22746172676574223a2273616d652e747874227d2c7b2270617468223a22436f6e74656e74732f52",
        "65736f75726365732f6d6f7665642e747874222c2274797065223a2266696c65222c2273697a65223a3130302c22736861323536223a226161386165",
        "333561666534333866653336633431633864303838626634366162613361366231373838303961353365663431356462653437656561333335306422",
        "2c22736f75726365223a226b656570222c2262617365223a7b2270617468223a22436f6e74656e74732f5265736f75726365732f73616d652e747874",
        "222c2273697a65223a3130302c22736861323536223a2261613861653335616665343338666533366334316338643038386266343661626133613662",
        "313738383039613533656634313564626534376565613333353064227d7d2c7b2270617468223a22436f6e74656e74732f5265736f75726365732f6e",
        "65772e62696e222c2274797065223a2266696c65222c2273697a65223a39392c22736861323536223a22353533353439363937306635393539653230",
        "61303230313231613236613630666464366134333738646431646634366635653934336439383763373636383261222c22736f75726365223a226e65",
        "77227d2c7b2270617468223a22436f6e74656e74732f5265736f75726365732f73616d652e747874222c2274797065223a2266696c65222c2273697a",
        "65223a3130302c22736861323536223a2261613861653335616665343338666533366334316338643038386266343661626133613662313738383039",
        "613533656634313564626534376565613333353064222c22736f75726365223a226b656570227d2c7b2270617468223a22436f6e74656e74732f5f43",
        "6f64655369676e6174757265222c2274797065223a22646972227d2c7b2270617468223a22436f6e74656e74732f5f436f64655369676e6174757265",
        "2f436f64655265736f7572636573222c2274797065223a2266696c65222c2273697a65223a3330302c22736861323536223a22323830386366643634",
        "36363062333562386334626665373734356634323063636333316263336534353662346337636465386130353530333439303064336236222c22736f",
        "75726365223a227061746368222c2262617365223a7b2270617468223a22436f6e74656e74732f5f436f64655369676e61747572652f436f64655265",
        "736f7572636573222c2273697a65223a3330302c22736861323536223a22363830313064316337303365613634313235353665333433326531616636",
        "66303063326661373133386539326530306633666330663632663834346261656264227d7d5d7d010000000000000000b80000000000000003020000",
        "00000000002e3201b8000000000000001900000000000000000100000000000000006400000000000000011b0b0000000000000a0000000000000001",
        "6e030000000000006207000000000000033200000000000000000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122",
        "232425262728292a2b2c2d2e2f303101d007000000000000e80300000000000000000363000000000000000001020001020001020001020001020001",
        "020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001020001",
        "02000102000102000102000102000102000102000102000200000000000000002b010000000000000000000000010000000000010000000000010000",
        "000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000",
        "000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000",
        "000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000",
        "000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000000000010000",
        "0000000100000000000100000000000100000000000100000000000100000000000100000000000301000000000000003200"
    ].joined()
    static let goldenHashes=[
        "Contents/Info.plist":"57413c27c8be946bcf1076f1881bbcc5f4f46486a18df2f568d98a10121c46cf",
        "Contents/MacOS/app":"873299e90dc6b0c18a2b2ba3cbd3b4e220ee473f3eb915c28839968b18c0b50c",
        "Contents/Resources/empty":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "Contents/Resources/moved.txt":"aa8ae35afe438fe36c41c8d088bf46aba3a6b178809a53ef415dbe47eea3350d",
        "Contents/Resources/new.bin":"5535496970f5959e20a020121a26a60fdd6a4378dd1df46f5e943d987c76682a",
        "Contents/Resources/same.txt":"aa8ae35afe438fe36c41c8d088bf46aba3a6b178809a53ef415dbe47eea3350d",
        "Contents/_CodeSignature/CodeResources":"2808cfd64660b35b8c4bfe7745f420ccc31bc3e456b4c7cde8a055034900d3b6",
    ]
    static func goldenPlist(_ version:String) -> Data {
        Data(("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key>" +
              "<string>org.example.golden</string><key>CFBundleShortVersionString</key><string>" + version +
              "</string></dict></plist>\n").utf8)
    }
    static var goldenBase:[String:Data] {
        ["Contents/Info.plist":goldenPlist("1.0-bunni"),
         "Contents/MacOS/app":Data((0..<3000).map { UInt8(($0*7)&255) }),
         "Contents/_CodeSignature/CodeResources":Data(String(repeating:"seal-1",count:50).utf8),
         "Contents/Resources/same.txt":Data(String(repeating:"unchanged\n",count:10).utf8)]
    }

    // MARK: helpers

    static let fm=FileManager.default
    static func sha(_ data:Data) -> String { SHA256.hash(data:data).map { String(format:"%02x",$0) }.joined() }
    static func hexData(_ text:String) -> Data {
        let digits=Array(text.utf8).map { $0 <= 0x39 ? $0-0x30 : $0-0x61+10 }
        return Data(stride(from:0,to:digits.count,by:2).map { digits[$0]<<4|digits[$0+1] })
    }
    static func le(_ value:UInt64, _ bytes:Int) -> [UInt8] { (0..<bytes).map { UInt8(truncatingIfNeeded:value>>(8*UInt64($0))) } }
    static func COPY(_ offset:Int, _ length:Int) -> [UInt8] { [1]+le(UInt64(offset),8)+le(UInt64(length),8) }
    static func ADD(_ offset:Int, _ delta:[UInt8]) -> [UInt8] { [2]+le(UInt64(offset),8)+le(UInt64(delta.count),8)+delta }
    static func INSERT(_ bytes:[UInt8]) -> [UInt8] { [3]+le(UInt64(bytes.count),8)+bytes }
    static let END:[UInt8]=[0]

    static func lzma(_ data:Data) throws -> Data {
        var out=Data()
        let filter=try OutputFilter(.compress,using:.lzma) { (piece:Data?) in if let piece { out.append(piece) } }
        try filter.write(data)
        try filter.finalize()
        return out
    }
    /// A patch file: magic, then LZMA of (u32 length, header, ops).
    static func patchFile(_ header:Data, _ ops:[UInt8], at file:URL, cut:Int=0) throws {
        var payload=Data(le(UInt64(header.count),4));payload.append(header);payload.append(contentsOf:ops)
        var body=try lzma(payload)
        if cut>0 { body=body.prefix(body.count-cut) }
        try (Data(BunniDelta.magic)+body).write(to:file)
    }
    static func json(_ header:[String:Any]) -> Data { try! JSONSerialization.data(withJSONObject:header) }

    /// A folder tree of files (and links), with the executable bit on the named files.
    static func tree(_ root:URL, _ files:[String:Data], links:[String:String]=[:], executables:Set<String>=[]) throws {
        try fm.createDirectory(at:root,withIntermediateDirectories:true)
        for (path,data) in files {
            let file=root.appendingPathComponent(path)
            try fm.createDirectory(at:file.deletingLastPathComponent(),withIntermediateDirectories:true)
            try data.write(to:file)
            chmod(file.path,executables.contains(path) ? 0o755 : 0o644)
        }
        for (path,target) in links {
            let file=root.appendingPathComponent(path)
            try fm.createDirectory(at:file.deletingLastPathComponent(),withIntermediateDirectories:true)
            try fm.createSymbolicLink(atPath:file.path,withDestinationPath:target)
        }
    }
    /// Every file's hash and mode, every link's text: what "the same bundle" means here.
    static func listing(_ root:URL) -> [String:String] {
        var out=[String:String]()
        guard let walker=fm.enumerator(atPath:root.path) else { return out }
        while let path=walker.nextObject() as? String {
            let full=root.appendingPathComponent(path).path
            var info=stat()
            guard lstat(full,&info) == 0 else { continue }
            switch info.st_mode & S_IFMT {
            case S_IFLNK: out[path]="link "+((try? fm.destinationOfSymbolicLink(atPath:full)) ?? "")
            case S_IFREG: out[path]=sha((try? Data(contentsOf:URL(fileURLWithPath:full))) ?? Data())+" "+String(info.st_mode & 0o7777,radix:8)
            case S_IFDIR: out[path]="dir"
            default: out[path]="other"
            }
        }
        return out
    }
    /// A header for `files` (path -> (size, sha256, source, extra keys)) with the folders they need.
    static func header(_ files:[(String,[String:Any])], identifier:String="org.example.delta", from:String="1.0", to:String="2.0", opsSize:Int, extra:[[String:Any]]=[]) -> [String:Any] {
        var folders=Set<String>(["Contents"])
        for (path,_) in files {
            var parts=path.split(separator:"/").dropLast().map(String.init)
            while !parts.isEmpty { folders.insert(parts.joined(separator:"/"));parts.removeLast() }
        }
        var entries:[[String:Any]]=folders.map { ["path":$0,"type":"dir"] }
        for (path,fields) in files { entries.append((["path":path,"type":"file"] as [String:Any]).merging(fields) { $1 }) }
        entries+=extra
        entries.sort { Array(($0["path"] as! String).utf8).lexicographicallyPrecedes(Array(($1["path"] as! String).utf8)) }
        let total=entries.compactMap { $0["size"] as? Int }.reduce(0,+)
        return ["format":1,"identifier":identifier,"from":from,"to":to,"opsSize":opsSize,"outputSize":total,"generator":"tests","entries":entries]
    }
    static func file(_ data:Data, _ source:String, base:(String,Data)?=nil, executable:Bool=false) -> [String:Any] {
        var fields:[String:Any]=["size":data.count,"sha256":sha(data),"source":source]
        if let base { fields["base"]=["path":base.0,"size":base.1.count,"sha256":sha(base.1)] }
        if executable { fields["executable"]=true }
        return fields
    }

    /// open + checkBase + build into a new `staged`; the error code, or nil when it built.
    @discardableResult
    static func build(_ patch:URL, base:URL, staged:URL, scratch:URL, stop:@escaping () -> Bool={ false }) -> BunniDeltaError? {
        try? fm.removeItem(at:staged)
        try? fm.createDirectory(at:scratch,withIntermediateDirectories:true)
        do {
            let opened=try BunniDelta.open(patch)
            try BunniDelta.checkBase(opened,base:base)
            try BunniDelta.build(opened,base:base,staged:staged,scratch:scratch,progress:{ _ in },stop:stop)
            return nil
        } catch let error as BunniDeltaError {
            precondition(!fm.fileExists(atPath:staged.path),"staging left behind after \(error.code)")
            precondition(((try? fm.contentsOfDirectory(atPath:scratch.path)) ?? []).isEmpty,"scratch left behind")
            return error
        } catch { fatalError("\(error)") }
    }

    /// A gzip file as Python's tarfile writes one: FNAME header, raw deflate at `level`, CRC-32 and length.
    static func gzip(_ raw:Data, level:Int32, name:String) -> Data {
        let z=UnsafeMutablePointer<z_stream>.allocate(capacity:1), size=1<<16
        let buffer=UnsafeMutablePointer<UInt8>.allocate(capacity:size)
        z.initialize(to:z_stream())
        defer { z.deinitialize(count:1);z.deallocate();buffer.deallocate() }
        precondition(deflateInit2_(z,level,Z_DEFLATED,-15,8,0,ZLIB_VERSION,Int32(MemoryLayout<z_stream>.size)) == Z_OK)
        var out=Data([0x1f,0x8b,8,8,0x10,0x20,0x30,0x40,0,0xff]+Array(name.utf8)+[0])
        raw.withUnsafeBytes { input in
            z.pointee.next_in=UnsafeMutablePointer(mutating:input.bindMemory(to:Bytef.self).baseAddress!)
            z.pointee.avail_in=uInt(input.count)
            var status:Int32
            repeat {
                z.pointee.next_out=buffer;z.pointee.avail_out=uInt(size)
                status=deflate(z,Z_FINISH)
                precondition(status == Z_OK || status == Z_STREAM_END || status == Z_BUF_ERROR)
                out.append(buffer,count:size-Int(z.pointee.avail_out))
            } while status != Z_STREAM_END
        }
        deflateEnd(z)
        let crc=raw.withUnsafeBytes { UInt32(truncatingIfNeeded:crc32(0,$0.bindMemory(to:Bytef.self).baseAddress,uInt($0.count))) }
        out.append(contentsOf:le(UInt64(crc),4)+le(UInt64(raw.count),4))
        return out
    }

    // MARK: the tests

    @MainActor static func main() async throws {
        let args=CommandLine.arguments
        if args.count >= 2 { exit(try await harness(Array(args.dropFirst()))) }
        let root=fm.temporaryDirectory.appendingPathComponent("bunni-delta-tests-\(UUID().uuidString)")
        try fm.createDirectory(at:root,withIntermediateDirectories:true)
        defer { try? fm.removeItem(at:root) }
        try golden(root.appendingPathComponent("golden"))
        try ops(root.appendingPathComponent("ops"))
        try headers(root.appendingPathComponent("headers"))
        try keep(root.appendingPathComponent("keep"))
        try rewrap(root.appendingPathComponent("gzip"))
        offers()
        try await decisions(root.appendingPathComponent("install"))
        try await downloads(root.appendingPathComponent("download"))
    }

    static func golden(_ root:URL) throws {
        let base=root.appendingPathComponent("Base.app"), staged=root.appendingPathComponent("Out.app")
        try tree(base,goldenBase,executables:["Contents/MacOS/app"])
        let payload=hexData(goldenPayload)
        let patch=root.appendingPathComponent("golden.delta1")
        try (Data(BunniDelta.magic)+lzma(payload)).write(to:patch)
        precondition(build(patch,base:base,staged:staged,scratch:root.appendingPathComponent("scratch")) == nil)
        let built=listing(staged).filter { !$0.value.hasPrefix("dir") && !$0.value.hasPrefix("link") }.mapValues { String($0.prefix(64)) }
        precondition(built == goldenHashes,"golden: \(built)")
        precondition(listing(staged)["Contents/Resources/link"] == "link same.txt")
        precondition(listing(staged)["Contents/MacOS/app"]?.hasSuffix(" 755") == true && listing(staged)["Contents/Info.plist"]?.hasSuffix(" 644") == true)
        print("PASS: golden vector")
    }

    static func ops(_ root:URL) throws {
        let baseInfo=Data((0..<100).map { UInt8(48+$0%10) })
        let big=Data((0..<(3<<20)).map { UInt8(truncatingIfNeeded:$0&*2654435761>>13) })
        let base=root.appendingPathComponent("Base.app"), staged=root.appendingPathComponent("Out.app"), scratch=root.appendingPathComponent("scratch")
        let seal=Data("seal".utf8)
        try tree(base,["Contents/Info.plist":baseInfo,"Contents/_CodeSignature/CodeResources":seal,"Contents/big":big])
        // COPY, ADD wrapping past 255, INSERT; an empty file; a 3 MiB file across the 1 MiB pieces.
        let info=baseInfo[10..<30]+Data(baseInfo[0..<5].map { $0 &+ 250 })+Data("new".utf8)
        var bigger=Data(big[(1<<20)..<(3<<20)]);bigger.append(Data(big[0..<(3<<19)].map { $0 &+ 1 }));bigger.append(Data(repeating:7,count:(1<<20)+3))
        var stream=COPY(10,20)+ADD(0,[UInt8](repeating:250,count:5))+INSERT(Array("new".utf8))+END
        stream+=COPY(1<<20,2<<20)+ADD(0,[UInt8](repeating:1,count:3<<19))+INSERT([UInt8](repeating:7,count:(1<<20)+3))+END
        stream+=END
        let files:[(String,[String:Any])]=[("Contents/Info.plist",file(info,"patch",base:("Contents/Info.plist",baseInfo))),
                                           ("Contents/big",file(bigger,"patch",base:("Contents/big",big))),
                                           ("Contents/empty",file(Data(),"new")),
                                           ("Contents/_CodeSignature/CodeResources",file(seal,"keep"))]
        let patch=root.appendingPathComponent("p.delta1")
        // Entry order is path order: Info.plist, _CodeSignature (keep), big, empty: ops in that order.
        try patchFile(json(header(files,opsSize:stream.count)),stream,at:patch)
        precondition(build(patch,base:base,staged:staged,scratch:scratch) == nil)
        precondition(try! Data(contentsOf:staged.appendingPathComponent("Contents/Info.plist")) == info)
        precondition(try! Data(contentsOf:staged.appendingPathComponent("Contents/big")) == bigger)
        precondition(try! Data(contentsOf:staged.appendingPathComponent("Contents/empty")).isEmpty)
        print("PASS: COPY, ADD (wrapping), INSERT, an empty file, a 3 MiB file across pieces")

        // Each broken stream throws its code and leaves nothing.
        let five=Data(baseInfo[0..<5])
        func one(_ data:Data, _ ops:[UInt8], source:String="patch", opsSize:Int?=nil, cut:Int=0) -> String? {
            let fields=source == "patch" ? file(data,"patch",base:("Contents/Info.plist",baseInfo)) : file(data,"new")
            try! patchFile(json(header([("Contents/Info.plist",fields),("Contents/_CodeSignature/CodeResources",file(seal,"keep"))],opsSize:opsSize ?? ops.count)),ops,at:patch,cut:cut)
            return build(patch,base:base,staged:staged,scratch:scratch)?.code
        }
        let cases:[(String,Data,[UInt8],String)]=[
            ("copy past the base",Data(baseInfo[95..<100])+Data("xxxxx".utf8),COPY(95,10)+END,"delta_bad_ops"),
            ("add past the base",five,ADD(98,[0,0,0,0,0])+END,"delta_bad_ops"),
            ("longer than size",five,COPY(0,6)+END,"delta_bad_ops"),
            ("shorter at END",five,COPY(0,4)+END,"delta_output_mismatch"),
            ("zero length",five,COPY(0,0)+COPY(0,5)+END,"delta_bad_ops"),
            ("unknown op",five,[9]+END,"delta_bad_ops"),
            ("stream ends early",five,COPY(0,5),"delta_bad_ops"),
            ("bytes after the last END",five,COPY(0,5)+END+END,"delta_bad_ops"),
        ]
        for (name,data,stream,code) in cases {
            let got=one(data,stream)
            precondition(got == code,"\(name): \(got ?? "built")")
        }
        precondition(one(five,COPY(0,5)+END,opsSize:17) == "delta_bad_ops","opsSize short")
        precondition(one(five,COPY(0,5)+END,opsSize:19) == "delta_bad_ops","opsSize long")
        precondition(one(five,COPY(0,5)+END,source:"new") == "delta_bad_ops","COPY in a new entry")
        let cut=one(five,COPY(0,5)+END,cut:12)
        precondition(cut == "delta_decode_failed" || cut == "delta_bad_ops" || cut == "delta_bad_header","LZMA stream cut: \(cut ?? "built")")
        print("PASS: rejected ops leave nothing behind")
    }

    static func headers(_ root:URL) throws {
        let base=root.appendingPathComponent("Base.app"), patch=root.appendingPathComponent("p.delta1")
        let seal=Data("seal".utf8), info=Data("info".utf8)
        try tree(base,["Contents/Info.plist":info,"Contents/_CodeSignature/CodeResources":seal])
        let stream=END+END
        let files:[(String,[String:Any])]=[("Contents/Info.plist",file(info,"keep")),("Contents/_CodeSignature/CodeResources",file(seal,"keep"))]
        func refused(_ header:Data, magic:[UInt8]=BunniDelta.magic) -> String {
            var payload=Data(le(UInt64(header.count),4));payload.append(header);payload.append(contentsOf:stream)
            try! (Data(magic)+lzma(payload)).write(to:patch)
            do { _ = try BunniDelta.open(patch);return "opened" } catch let error as BunniDeltaError { return error.code } catch { return "\(error)" }
        }
        let empty=file(Data(),"new")
        func with(_ extra:[[String:Any]], change:(inout [String:Any]) -> Void={ _ in }) -> Data {
            var h=header(files,opsSize:stream.count,extra:extra);change(&h);return json(h)
        }
        precondition(refused(with([])) == "opened")
        precondition(refused(with([]),magic:Array("BUNNIDELTA2\n".utf8)) == "delta_bad_header","magic")
        precondition(refused(with([]) { $0["format"]=2 }) == "delta_unsupported_format")
        func entry(_ path:String, _ fields:[String:Any]=empty) -> [String:Any] { (["path":path,"type":"file"] as [String:Any]).merging(fields) { $1 } }
        let bad:[(String,Data)]=[
            ("out of order",with([]) { h in h["entries"]=Array((h["entries"] as! [[String:Any]]).reversed()) }),
            ("duplicate",with([entry("Contents/Info.plist")])),
            ("case only",with([entry("Contents/info.plist")])),
            ("dot dot",with([entry("Contents/../x")])),
            ("absolute",with([entry("/Contents/x")])),
            ("not under Contents",with([entry("Other/x")])),
            ("parent missing",with([entry("Contents/MacOS/x")])),
            ("link climbing out",with([["path":"Contents/out","type":"link","target":"../../etc"]])),
            ("non-ASCII",with([entry("Contents/é")])),
            ("no Info.plist",with([]) { h in h["entries"]=(h["entries"] as! [[String:Any]]).filter { $0["path"] as? String != "Contents/Info.plist" } }),
            ("too many",with((0...BunniDelta.entryLimit).map { entry(String(format:"Contents/z%05d",$0)) })),
            ("outputSize",with([]) { $0["outputSize"]=1 }),
            ("base on new",with([entry("Contents/n",empty.merging(["base":["path":"Contents/Info.plist"]]) { $1 })])),
            ("patch without base hash",with([entry("Contents/n",["size":0,"sha256":sha(Data()),"source":"patch","base":["path":"Contents/Info.plist"]])])),
            ("gzip on keep",with([entry("Contents/n",file(info,"keep",base:("Contents/Info.plist",info)).merging(["gzip":["header":"1f8b0800000000000000","trailer":"0000000000000000","level":3,"memLevel":8,"strategy":0,"rawSize":0,"baseRawSize":0]]) { $1 })])),
            ("not JSON",Data("{{{{".utf8)),
        ]
        for (name,data) in bad {
            let got=refused(data)
            precondition(got == "delta_bad_header","\(name): \(got)")
        }
        precondition(refused(Data(count:BunniDelta.headerLimit+1)) == "delta_bad_header","header over 4 MiB")
        print("PASS: rejected headers")
    }

    static func keep(_ root:URL) throws {
        let base=root.appendingPathComponent("Base.app"), staged=root.appendingPathComponent("Out.app"), scratch=root.appendingPathComponent("scratch")
        let seal=Data("seal".utf8), info=Data("info".utf8), tool=Data((0..<70_000).map { UInt8(truncatingIfNeeded:$0) })
        try tree(base,["Contents/Info.plist":info,"Contents/_CodeSignature/CodeResources":seal,"Contents/tool":tool])
        let value:[UInt8]=[0x78]
        precondition(setxattr(base.appendingPathComponent("Contents/tool").path,"com.example.test",value,1,0,XATTR_NOFOLLOW) == 0)
        let files:[(String,[String:Any])]=[("Contents/Info.plist",file(info,"keep")),("Contents/_CodeSignature/CodeResources",file(seal,"keep")),
                                           ("Contents/tool",file(tool,"keep",executable:true)),
                                           ("Contents/copy",file(tool,"keep",base:("Contents/tool",tool)))]
        let patch=root.appendingPathComponent("p.delta1")
        try patchFile(json(header(files,opsSize:0)),[],at:patch)
        precondition(build(patch,base:base,staged:staged,scratch:scratch) == nil)
        for name in ["Contents/tool","Contents/copy"] {
            let path=staged.appendingPathComponent(name).path
            precondition(try! Data(contentsOf:URL(fileURLWithPath:path)) == tool)
            precondition(getxattr(path,"com.example.test",nil,0,0,XATTR_NOFOLLOW) < 0,"an attribute travelled into \(name)")
        }
        precondition(listing(staged)["Contents/tool"]?.hasSuffix(" 755") == true && listing(staged)["Contents/copy"]?.hasSuffix(" 644") == true)
        // A base file changed after checkBase (same size, other bytes) is caught by the hash of the new file.
        let opened=try BunniDelta.open(patch)
        try BunniDelta.checkBase(opened,base:base)
        var changed=tool;changed[0]^=1
        try changed.write(to:base.appendingPathComponent("Contents/tool"))
        try? fm.removeItem(at:staged)
        do { try BunniDelta.build(opened,base:base,staged:staged,scratch:scratch,progress:{ _ in },stop:{ false });fatalError("Built from a changed base") }
        catch let error as BunniDeltaError { precondition(error.code == "delta_base_mismatch" && !fm.fileExists(atPath:staged.path)) }
        // A missing base file is caught before anything is built.
        try fm.removeItem(at:base.appendingPathComponent("Contents/tool"))
        precondition(build(patch,base:base,staged:staged,scratch:scratch)?.code == "delta_base_mismatch")
        // A stop is honoured and leaves nothing.
        try tool.write(to:base.appendingPathComponent("Contents/tool"))
        precondition(build(patch,base:base,staged:staged,scratch:scratch,stop:{ true })?.code == "delta_stopped")
        print("PASS: kept files are cloned or copied, checked, stripped of attributes and get the manifest's mode")
    }

    static func rewrap(_ root:URL) throws {
        let base=root.appendingPathComponent("Base.app"), staged=root.appendingPathComponent("Out.app"), scratch=root.appendingPathComponent("scratch")
        var generator=SystemRandomNumberGenerator()
        let shared=Data((0..<(2<<20)).map { _ in UInt8.random(in:0...255,using:&generator) })
        let text=Data(String(repeating:"engine line\n",count:100_000).utf8)
        let oldRaw=shared+text, newRaw=Data(shared[0..<(1<<20)])+Data("changed".utf8)+Data(shared[(1<<20)...])+text
        let oldGz=gzip(oldRaw,level:3,name:"engine.tar"), newGz=gzip(newRaw,level:3,name:"engine.tar")
        let seal=Data("seal".utf8), info=Data("info".utf8)
        try tree(base,["Contents/Info.plist":info,"Contents/_CodeSignature/CodeResources":seal,"Contents/engine.tar.gz":oldGz])
        let headerBytes=newGz.prefix(10+11), trailer=newGz.suffix(8)
        let stream=COPY(0,1<<20)+INSERT(Array("changed".utf8))+COPY(1<<20,oldRaw.count-(1<<20))+END
        func entry(level:Int) -> [String:Any] {
            file(newGz,"patch",base:("Contents/engine.tar.gz",oldGz)).merging(["gzip":[
                "header":headerBytes.map { String(format:"%02x",$0) }.joined(),"trailer":trailer.map { String(format:"%02x",$0) }.joined(),
                "level":level,"memLevel":8,"strategy":0,"rawSize":newRaw.count,"baseRawSize":oldRaw.count]]) { $1 }
        }
        let patch=root.appendingPathComponent("p.delta1")
        for (level,code) in [(3,nil),(6,"delta_gzip_mismatch")] as [(Int,String?)] {
            let files:[(String,[String:Any])]=[("Contents/Info.plist",file(info,"keep")),("Contents/_CodeSignature/CodeResources",file(seal,"keep")),
                                               ("Contents/engine.tar.gz",entry(level:level))]
            try patchFile(json(header(files,opsSize:stream.count)),stream,at:patch)
            let got=build(patch,base:base,staged:staged,scratch:scratch)
            precondition(got?.code == code,"level \(level): \(got?.code ?? "built")")
            if code == nil { precondition(try! Data(contentsOf:staged.appendingPathComponent("Contents/engine.tar.gz")) == newGz) }
            let opened=try BunniDelta.open(patch)
            let space=BunniDelta.space(opened,cloning:true)
            precondition(space.staged == Int64(newGz.count) && space.scratch == Int64(oldRaw.count))
            precondition(BunniDelta.space(opened,cloning:false).staged == Int64(newGz.count+info.count+seal.count))
        }
        // Wrong ops under a re-wrap are the ops' fault, not zlib's: the trailer's CRC tells them apart.
        let wrong=COPY(0,1<<20)+INSERT(Array("CHANGED".utf8))+COPY(1<<20,oldRaw.count-(1<<20))+END
        let files:[(String,[String:Any])]=[("Contents/Info.plist",file(info,"keep")),("Contents/_CodeSignature/CodeResources",file(seal,"keep")),
                                           ("Contents/engine.tar.gz",entry(level:3))]
        try patchFile(json(header(files,opsSize:wrong.count)),wrong,at:patch)
        precondition(build(patch,base:base,staged:staged,scratch:scratch)?.code == "delta_output_mismatch")
        print("PASS: the gzip re-wrap rebuilds the archive byte for byte, and a wrong level is delta_gzip_mismatch")
    }

    static func offers() {
        func release(tag:String="v1.6.8-bunni", draft:Bool=false, assets:[[String:Any]]) -> Data {
            try! JSONSerialization.data(withJSONObject:["tag_name":tag,"draft":draft,"prerelease":false,"assets":assets])
        }
        func asset(_ name:String, size:Int=2_000_000, digest:String?="sha256:"+String(repeating:"A",count:64), url:String?=nil, state:String?="uploaded") -> [String:Any] {
            var a:[String:Any]=["name":name,"size":size,"browser_download_url":url ?? "https://github.com/ayyneya/recall-bnuy/releases/download/v1.6.8-bunni/\(name)"]
            if let digest { a["digest"]=digest }
            if let state { a["state"]=state }
            return a
        }
        let full:Int64=251_000_000
        let others=[asset("Recall-1.6.8-bunni.dmg",size:251_000_000),asset("Recall-1.6.8-bunni.dmg.sha256",size:91),
                    asset("Recall-1.6.8-bunni.from-1.6.7-bunni.2.delta1"),asset("Recall-1.6.8-bunni.from-1.6.7-bunni.delta1")]
        let mine=asset("Recall-1.6.8-bunni.from-1.6.7-bunni.3.delta1",size:1_700_000)
        let found=BunniUpdate.offer(in:release(assets:others+[mine]),from:"1.6.7-bunni.3",to:"1.6.8-bunni",fullSize:full)
        precondition(found?.size == 1_700_000 && found?.sha256 == String(repeating:"a",count:64) && found?.url.lastPathComponent == "Recall-1.6.8-bunni.from-1.6.7-bunni.3.delta1")
        precondition(BunniUpdate.offer(in:release(assets:others+[mine]),from:"1.6.7-bunni",to:"1.6.8-bunni",fullSize:full)?.url.lastPathComponent == "Recall-1.6.8-bunni.from-1.6.7-bunni.delta1")
        precondition(BunniUpdate.offer(in:release(assets:[asset("Bunni-1.6.8-bunni.from-1.6.7-bunni.3.delta1")]),from:"1.6.7-bunni.3",to:"1.6.8-bunni",fullSize:full) != nil,"renamed prefix")
        precondition(BunniUpdate.offer(in:release(tag:"1.6.8-bunni",assets:[mine]),from:"1.6.7-bunni.3",to:"1.6.8-bunni",fullSize:full) != nil,"bare tag")
        let refused:[(String,Data)]=[
            ("no digest",release(assets:[asset(mine["name"] as! String,digest:nil)])),
            ("short digest",release(assets:[asset(mine["name"] as! String,digest:"sha256:abc")])),
            ("http",release(assets:[asset(mine["name"] as! String,url:"http://github.com/x.delta1")])),
            ("two matches",release(assets:[mine,asset("Other-1.6.8-bunni.from-1.6.7-bunni.3.delta1")])),
            ("size 0",release(assets:[asset(mine["name"] as! String,size:0)])),
            ("over half the image",release(assets:[asset(mine["name"] as! String,size:130_000_000)])),
            ("not uploaded",release(assets:[asset(mine["name"] as! String,state:"starter")])),
            ("wrong tag",release(tag:"v1.6.9-bunni",assets:[mine])),
            ("draft",release(draft:true,assets:[mine])),
            ("none",release(assets:others)),
            ("not JSON",Data("[]".utf8)),
        ]
        for (name,data) in refused {
            precondition(BunniUpdate.offer(in:data,from:"1.6.7-bunni.3",to:"1.6.8-bunni",fullSize:full) == nil,name)
        }
        print("PASS: the right patch asset among the release's, and none when anything is off")
    }

    final class Calls: @unchecked Sendable { var full=0, find=0, verify=0; var task:Task<Void,Error>? }

    static func decisions(_ root:URL) async throws {
        let apps=root.appendingPathComponent("Applications"), app=apps.appendingPathComponent("Test.app")
        let work=root.appendingPathComponent("cache/update")
        func plist(_ version:String) -> Data {
            try! PropertyListSerialization.data(fromPropertyList:["CFBundleIdentifier":"org.example.delta","CFBundleShortVersionString":version],format:.xml,options:0)
        }
        let seal1=Data("seal 1".utf8), seal2=Data("seal 2".utf8)
        let binary=Data((0..<200_000).map { UInt8(truncatingIfNeeded:$0&*31) })
        var binary2=binary;binary2.append(Data("more".utf8))
        let oldFiles=["Contents/Info.plist":plist("1.0"),"Contents/_CodeSignature/CodeResources":seal1,"Contents/MacOS/Test":binary,
                      "Contents/Resources/keep.txt":Data("kept".utf8)]
        let newFiles=["Contents/Info.plist":plist("2.0"),"Contents/_CodeSignature/CodeResources":seal2,"Contents/MacOS/Test":binary2,
                      "Contents/Resources/keep.txt":Data("kept".utf8)]
        let expected=root.appendingPathComponent("Expected.app")
        try tree(expected,newFiles,executables:["Contents/MacOS/Test"])
        func fresh() throws {
            try? fm.removeItem(at:apps)
            try tree(app,oldFiles,executables:["Contents/MacOS/Test"])
        }
        func patch(_ name:String, identifier:String="org.example.delta", damage:Bool=false) throws -> BunniUpdate.Offer {
            let tail=Array("more".utf8)
            var stream=INSERT(Array(newFiles["Contents/Info.plist"]!))+END
            stream+=COPY(0,binary.count)+INSERT(damage ? Array("MORE".utf8) : tail)+END
            stream+=INSERT(Array(seal2))+END
            let files:[(String,[String:Any])]=[("Contents/Info.plist",file(newFiles["Contents/Info.plist"]!,"new")),
                                               ("Contents/MacOS/Test",file(binary2,"patch",base:("Contents/MacOS/Test",binary),executable:true)),
                                               ("Contents/Resources/keep.txt",file(Data("kept".utf8),"keep")),
                                               ("Contents/_CodeSignature/CodeResources",file(seal2,"new"))]
            let url=root.appendingPathComponent(name)
            try patchFile(json(header(files,identifier:identifier,from:"1.0",to:"2.0",opsSize:stream.count)),stream,at:url)
            let data=try Data(contentsOf:url)
            return BunniUpdate.Offer(url:url,size:Int64(data.count),sha256:sha(data),from:"1.0",to:"2.0")
        }
        let update=AvailableUpdate(version:"2.0",notes:[],page:URL(string:"https://github.com")!,download:URL(string:"https://github.com/x.dmg")!,
                                   size:250_000_000,sha256:String(repeating:"0",count:64),checksum:nil)
        let suite="bunni-delta-tests-\(UUID().uuidString)"
        let defaults=UserDefaults(suiteName:suite)!
        defer { defaults.removePersistentDomain(forName:suite) }
        func seams(_ calls:Calls, offer:BunniUpdate.Offer?, verifyFails:Bool=false, stopAt:Int?=nil) -> BunniUpdate.Seams {
            var s=BunniUpdate.Seams(defaults:defaults,
                findOffer:{ _,from in calls.find+=1;precondition(from == "1.0");return offer },
                verify:{ staged,_,_,version in
                    calls.verify+=1
                    precondition(version == "2.0" && staged.lastPathComponent == ".Test 2.0.app")
                    if verifyFails { throw SetupFailure(code:"update_signature_invalid") }
                },
                full:{ _,_,_,_,_,_ in calls.full+=1 })
            if let stopAt { s.entry={ n in if n == stopAt { calls.task?.cancel() } } }
            return s
        }
        func leftovers() -> [String] { ((try? fm.contentsOfDirectory(atPath:apps.path)) ?? []).filter { $0.hasPrefix(".") } }
        func run(_ s:BunniUpdate.Seams, calls:Calls) async -> Error? {
            let task=Task { try await BunniUpdate.install(update,over:app,team:"team",identifier:"org.example.delta",work:work,progress:{ _ in },seams:s) }
            calls.task=task
            do { try await task.value;return nil } catch { return error }
        }

        // Success: the folder is swapped for the target, the full path never runs, nothing is left.
        try fresh()
        var calls=Calls()
        let first=try patch("good.delta1")
        let patched=await run(seams(calls,offer:first),calls:calls)
        precondition(patched == nil)
        precondition(listing(app) == listing(expected),"the patched app differs from the target")
        precondition(calls.full == 0 && calls.verify == 1 && leftovers().isEmpty)
        precondition(defaults.string(forKey:BunniUpdate.attemptKey) == nil && defaults.string(forKey:BunniUpdate.resultKey)?.hasPrefix("delta 1.0>2.0 ok") == true)
        precondition(!fm.fileExists(atPath:work.deletingLastPathComponent().appendingPathComponent("update-delta").path))

        // Each failure goes the full path exactly once and leaves the app as it was.
        let original=try { try fresh();return listing(app) }()
        let good=try patch("good.delta1")
        let damaged=try patch("damaged.delta1",damage:true), other=try patch("other.delta1",identifier:"org.example.other")
        let failures:[(String,BunniUpdate.Offer?,Bool,(() throws -> Void)?)]=[
            ("delta_hash_mismatch",BunniUpdate.Offer(url:good.url,size:good.size,sha256:String(repeating:"1",count:64),from:"1.0",to:"2.0"),false,nil),
            ("delta_output_mismatch",damaged,false,nil),
            ("delta_wrong_app",other,false,nil),
            ("delta_signature_invalid",good,true,nil),
            ("delta_base_mismatch",good,false,{ try Data("changed".utf8).write(to:app.appendingPathComponent("Contents/Resources/keep.txt")) }),
        ]
        for (code,offer,verifyFails,damage) in failures {
            try fresh()
            defaults.removeObject(forKey:BunniUpdate.attemptKey)
            try damage?()
            let before=listing(app)
            calls=Calls()
            let result=await run(seams(calls,offer:offer,verifyFails:verifyFails),calls:calls)
            precondition(result == nil)
            precondition(calls.full == 1,"\(code): full ran \(calls.full) times")
            precondition(listing(app) == before && leftovers().isEmpty,"\(code): the app changed or staging was left")
            let line=defaults.string(forKey:BunniUpdate.resultKey) ?? ""
            precondition(line.contains("failed \(code)") && line.hasSuffix("full download"),"\(code): \(line)")
        }
        // The one-strike rule: after a failed apply (here the signature check), the same pair is not tried again.
        try fresh()
        calls=Calls()
        let strike=await run(seams(calls,offer:good),calls:calls)
        precondition(strike == nil && calls.full == 1 && listing(app) == original)
        precondition(defaults.string(forKey:BunniUpdate.resultKey)?.contains("delta_previous_attempt") == true)
        precondition(!fm.fileExists(atPath:work.deletingLastPathComponent().appendingPathComponent("update-delta").path),"the strike left the patch room")
        defaults.removeObject(forKey:BunniUpdate.attemptKey)
        // No offer, or patches switched off: straight to the full path.
        calls=Calls()
        let none=await run(seams(calls,offer:nil),calls:calls)
        precondition(none == nil && calls.full == 1 && calls.find == 1)
        defaults.set(false,forKey:BunniUpdate.switchKey)
        calls=Calls()
        let off=await run(seams(calls,offer:good),calls:calls)
        precondition(off == nil && calls.full == 1 && calls.find == 0)
        defaults.removeObject(forKey:BunniUpdate.switchKey)
        // A cancel during the build: rethrown, no full path, the app untouched, the attempt key cleared.
        try fresh()
        calls=Calls()
        let cancelled=await run(seams(calls,offer:good,stopAt:2),calls:calls)
        precondition(cancelled != nil && calls.full == 0 && listing(app) == original && leftovers().isEmpty)
        precondition(defaults.string(forKey:BunniUpdate.attemptKey) == nil)
        precondition(BunniUpdate.allowed(app,defaults:defaults) && !BunniUpdate.allowed(URL(fileURLWithPath:"/Volumes/Recall/Test.app"),defaults:defaults))
        print("PASS: install decisions: patch, fall back once on every failure, one strike, switch, cancel")
    }

    final class Stub: URLProtocol {
        static var body=Data(), honourRange=true, ranges:[String]=[]
        override class func canInit(with request:URLRequest) -> Bool { request.url?.host == "stub.invalid" }
        override class func canonicalRequest(for request:URLRequest) -> URLRequest { request }
        override func startLoading() {
            let range=request.value(forHTTPHeaderField:"Range")
            Stub.ranges.append(range ?? "")
            var status=200, data=Stub.body, fields=["Content-Length":String(Stub.body.count)]
            if Stub.honourRange,let range,let from=Int(range.dropFirst(6).dropLast()) {
                status=206;data=Stub.body.subdata(in:from..<Stub.body.count)
                fields=["Content-Length":String(data.count),"Content-Range":"bytes \(from)-\(Stub.body.count-1)/\(Stub.body.count)"]
            }
            client?.urlProtocol(self,didReceive:HTTPURLResponse(url:request.url!,statusCode:status,httpVersion:"HTTP/1.1",headerFields:fields)!,cacheStoragePolicy:.notAllowed)
            client?.urlProtocol(self,didLoad:data)
            client?.urlProtocolDidFinishLoading(self)
        }
        override func stopLoading() {}
    }

    static func downloads(_ root:URL) async throws {
        try fm.createDirectory(at:root,withIntermediateDirectories:true)
        let body=Data((0..<300_000).map { UInt8(truncatingIfNeeded:$0&*7) }), digest=sha(body), size=Int64(body.count)
        let source=root.appendingPathComponent("source.bin"), file=root.appendingPathComponent("\(digest).delta1")
        let part=URL(fileURLWithPath:file.path+".part")
        try body.write(to:source)
        // A file: URL.
        try await BunniDownload.fetch(source,to:file,size:size,sha256:digest) { _ in }
        precondition(try! Data(contentsOf:file) == body && !fm.fileExists(atPath:part.path))
        // A finished file is not fetched again.
        try await BunniDownload.fetch(root.appendingPathComponent("missing"),to:file,size:size,sha256:digest) { _ in }
        try fm.removeItem(at:file)
        // Over HTTP (a local stub): a part continues with a range request and a 206.
        let configuration=URLSessionConfiguration.ephemeral
        configuration.protocolClasses=[Stub.self]
        let remote=URL(string:"https://stub.invalid/patch")!
        Stub.body=body;Stub.ranges=[]
        try body.prefix(100_000).write(to:part)
        try await BunniDownload.fetch(remote,to:file,size:size,sha256:digest,configuration:configuration,pause:0) { _ in }
        precondition(try! Data(contentsOf:file) == body && Stub.ranges == ["bytes=100000-"],"\(Stub.ranges)")
        try fm.removeItem(at:file)
        // A server that ignores the range answers 200: the part starts over.
        Stub.honourRange=false;Stub.ranges=[]
        try Data(repeating:9,count:50_000).write(to:part)
        try await BunniDownload.fetch(remote,to:file,size:size,sha256:digest,configuration:configuration,pause:0) { _ in }
        precondition(try! Data(contentsOf:file) == body && Stub.ranges == ["bytes=50000-"])
        try fm.removeItem(at:file)
        // A wrong hash deletes the part.
        do { try await BunniDownload.fetch(remote,to:file,size:size,sha256:String(repeating:"0",count:64),configuration:configuration,pause:0) { _ in };fatalError("Accepted a wrong hash") }
        catch let error as BunniDeltaError { precondition(error.code == "delta_hash_mismatch") }
        precondition(!fm.fileExists(atPath:part.path) && !fm.fileExists(atPath:file.path))
        // More bytes than the asset's size: refused, part deleted.
        do { try await BunniDownload.fetch(remote,to:file,size:size-1,sha256:digest,configuration:configuration,pause:0) { _ in };fatalError("Accepted too many bytes") }
        catch let error as BunniDeltaError { precondition(error.code == "delta_hash_mismatch") }
        precondition(!fm.fileExists(atPath:part.path))
        print("PASS: the patch download resumes, restarts on 200, refuses a wrong hash and short-circuits when done")
    }

    // MARK: the harness

    static func harness(_ args:[String]) async throws -> Int32 {
        switch (args.first,args.count) {
        case ("apply",4):
            let base=URL(fileURLWithPath:args[1]), staged=URL(fileURLWithPath:args[3])
            let scratch=fm.temporaryDirectory.appendingPathComponent("bunni-delta-harness-\(UUID().uuidString)")
            try fm.createDirectory(at:scratch,withIntermediateDirectories:true)
            defer { try? fm.removeItem(at:scratch) }
            do {
                let patch=try BunniDelta.open(URL(fileURLWithPath:args[2]))
                try BunniDelta.checkBase(patch,base:base)
                try BunniDelta.build(patch,base:base,staged:staged,scratch:scratch,progress:{ _ in },stop:{ false })
                print("BUILT")
                return 0
            } catch let error as BunniDeltaError {
                FileHandle.standardError.write(Data("\(error.code) \(error.at)\n".utf8))
                return 1
            }
        case ("update",5),("update",6):
            let app=URL(fileURLWithPath:args[1]), image=URL(fileURLWithPath:args[3]), version=args[4]
            precondition(!app.path.hasPrefix("/Applications"),"Use a scratch copy")
            guard let team=UpdateInstaller.team(of:app) else { fatalError("The stand-in app has no certificate") }
            let identifier=NSDictionary(contentsOf:app.appendingPathComponent("Contents/Info.plist"))?["CFBundleIdentifier"] as! String
            let imageData=try Data(contentsOf:image,options:.alwaysMapped)
            let update=AvailableUpdate(version:version,notes:[],page:URL(string:"https://github.com")!,download:image,
                                       size:Int64(imageData.count),sha256:sha(imageData),checksum:nil)
            var offer:BunniUpdate.Offer?=nil
            if args[2] != "-" {
                let patch=URL(fileURLWithPath:args[2]), data=try Data(contentsOf:patch)
                offer=BunniUpdate.Offer(url:patch,size:Int64(data.count),sha256:sha(data),from:BunniUpdate.installedVersion(app) ?? "",to:version)
            }
            let defaults=UserDefaults(suiteName:"org.overwatch2mac.launcher.bunni.delta-e2e")!
            let work=fm.temporaryDirectory.appendingPathComponent("bunni-delta-e2e/update")
            let stopAt=args.count == 6 ? Int(args[5]) : nil
            final class Box: @unchecked Sendable { var task:Task<Void,Error>? }
            let box=Box()
            var seams=BunniUpdate.Seams.live
            seams.defaults=defaults
            seams.findOffer={ [offer] _,_ in offer }
            seams.entry={ n in
                if n == 0 { print("BUILDING");fflush(stdout) }
                if n == stopAt { box.task?.cancel() }
            }
            let task=Task { try await BunniUpdate.install(update,over:app,team:team,identifier:identifier,work:work,progress:{ _ in },seams:seams) }
            box.task=task
            do {
                try await task.value
                print("UPDATED",defaults.string(forKey:BunniUpdate.resultKey) ?? "")
                return 0
            } catch {
                if task.isCancelled { print("CANCELLED",defaults.string(forKey:BunniUpdate.resultKey) ?? "");return 3 }
                print("FAILED",error,defaults.string(forKey:BunniUpdate.resultKey) ?? "")
                return 1
            }
        default:
            FileHandle.standardError.write(Data("usage: delta apply BASE.app PATCH OUT.app | delta update APP PATCH DMG VERSION [stop-after-entries]\n".utf8))
            return 2
        }
    }
}
