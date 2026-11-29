import CryptoKit
import Darwin
import Foundation
import Observation
import os

// Update by patch (docs/bunni-delta-updates-spec.md, 5.2): when the release offers a `.delta1` for the installed
// version, download it (a few MB), build the new app beside the installed one, check it with the full path's own
// signature check and swap it in the same way. Any failure before the swap falls back to the full download in the same
// click, so a patch can only save time. Replaces UpdateInstaller.install at its one call site (AppModel.installUpdate).
enum BunniUpdate {
    struct Offer: Equatable, Sendable {
        let url: URL; let size: Int64; let sha256: String; let from: String; let to: String
    }
    /// Seams for tests; `.live` is the real thing.
    struct Seams: @unchecked Sendable {
        var defaults: UserDefaults
        var findOffer: @Sendable (_ update: AvailableUpdate, _ from: String) async -> Offer?
        var verify: @Sendable (_ app: URL, _ team: String, _ identifier: String, _ version: String) throws -> Void
        var full: @Sendable (_ update: AvailableUpdate, _ app: URL, _ team: String, _ identifier: String,
                             _ work: URL, _ progress: @escaping @Sendable (Double) -> Void) async throws -> Void
        /// Hears the number of each entry as the build reaches it (the test harness stops or kills it there).
        var entry: @Sendable (Int) -> Void = { _ in }
        static let live=Seams(defaults:.standard,
                              findOffer:{ await BunniUpdate.fetchOffer(for:$0,from:$1) },
                              verify:{ try UpdateInstaller.verify($0,team:$1,identifier:$2,version:$3) },
                              full:{ try await UpdateInstaller.install($0,over:$1,team:$2,identifier:$3,work:$4,progress:$5) })
    }

    static let switchKey="bunniDeltaUpdates", attemptKey="bunniDeltaAttempt", gzipKey="bunniDeltaGzipBroken", resultKey="bunniLastUpdate"
    static let limit:Int64=512<<20
    static let budget:TimeInterval=600

    /// The patch asset for from -> to in GitHub's JSON for one release. Nil unless everything holds (spec 5.2.1).
    static func offer(in release:Data, from:String, to:String, fullSize:Int64) -> Offer? {
        guard let object=(try? JSONSerialization.jsonObject(with:release)) as? [String:Any] else { return nil }
        if object["draft"] as? Bool == true || object["prerelease"] as? Bool == true { return nil }
        guard let tag=object["tag_name"] as? String,tag == "v"+to || tag == to else { return nil }
        let suffix="-\(to).from-\(from).delta1"
        let matches=(object["assets"] as? [[String:Any]] ?? []).filter { ($0["name"] as? String)?.hasSuffix(suffix) == true }
        guard matches.count == 1,let asset=matches.first else { return nil }
        if asset["state"] != nil && asset["state"] as? String != "uploaded" { return nil }
        guard let url=(asset["browser_download_url"] as? String).flatMap(URL.init(string:)),url.scheme == "https",
              let size=(asset["size"] as? NSNumber)?.int64Value,size>0,size <= fullSize/2,size <= limit,
              let digest=asset["digest"] as? String,digest.hasPrefix("sha256:") else { return nil }
        let sha=String(digest.dropFirst(7)).lowercased()
        guard sha.range(of:"^[0-9a-f]{64}$",options:.regularExpression) != nil else { return nil }
        return Offer(url:url,size:size,sha256:sha,from:from,to:to)
    }
    /// GET .../releases/tags/v<version> on the fork's repository; nil on any failure.
    static func fetchOffer(for update:AvailableUpdate, from:String) async -> Offer? {
        guard let feed=URL(string:"https://api.github.com/repos/\(Brand.forkPath)/releases/tags/v\(update.version)") else { return nil }
        var request=URLRequest(url:feed,cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:10)
        request.setValue("application/vnd.github+json",forHTTPHeaderField:"Accept")
        request.setValue(Brand.name,forHTTPHeaderField:"User-Agent")
        guard let (data,response)=try? await URLSession(configuration:.ephemeral).data(for:request),
              (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
        return offer(in:data,from:from,to:update.version,fullSize:update.size)
    }

    /// The version of the app on disk (not the running one, which a hand-copied app may differ from).
    static func installedVersion(_ app:URL) -> String? {
        NSDictionary(contentsOf:app.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String
    }
    /// Step 1 of 5.2.2: patches on, the app and its folder writable, not on a disk image or translocated.
    static func allowed(_ app:URL, defaults:UserDefaults) -> Bool {
        let fm=FileManager.default
        return defaults.object(forKey:switchKey) as? Bool != false
            && fm.isWritableFile(atPath:app.deletingLastPathComponent().path) && fm.isWritableFile(atPath:app.path)
            && !app.path.hasPrefix("/Volumes/") && !app.path.contains("/AppTranslocation/")
    }

    /// Same signature as UpdateInstaller.install, which it replaces at the one call site.
    static func install(_ update:AvailableUpdate, over app:URL, team:String, identifier:String,
                        work:URL, progress:@escaping @Sendable (Double) -> Void) async throws {
        try await install(update,over:app,team:team,identifier:identifier,work:work,progress:progress,seams:.live)
    }
    static func install(_ update:AvailableUpdate, over app:URL, team:String, identifier:String,
                        work:URL, progress:@escaping @Sendable (Double) -> Void, seams:Seams) async throws {
        if allowed(app,defaults:seams.defaults),let from=installedVersion(app),let offer=await seams.findOffer(update,from) {
            let began=Date(), pair="\(from)>\(update.version)"
            do {
                try await installDelta(offer,update,over:app,team:team,identifier:identifier,work:work,progress:progress,seams:seams)
                let size=ByteCountFormatter.string(fromByteCount:offer.size,countStyle:.file)
                record(["delta",pair,"ok",size,String(format:"%.1fs",Date().timeIntervalSince(began))],identifier:identifier,defaults:seams.defaults)
                return
            } catch {
                if Task.isCancelled || error is CancellationError {
                    record(["delta",pair,"cancelled"],identifier:identifier,defaults:seams.defaults)
                    throw error
                }
                let failure=error as? BunniDeltaError ?? BunniDeltaError(code:"delta_io_failed",at:String(describing:type(of:error)))
                let place=failure.at.isEmpty ? failure.code+";" : failure.code+" "+failure.at+";"
                record(["delta",pair,"failed",place,"full","download"],identifier:identifier,defaults:seams.defaults)
            }
        }
        progress(0)
        try await seams.full(update,app,team,identifier,work,progress)
    }

    /// One line for support, in the log and in defaults (`defaults read org.overwatch2mac.launcher.bunni bunniLastUpdate`).
    static func record(_ words:[String], identifier:String, defaults:UserDefaults) {
        let line=words.filter { !$0.isEmpty }.joined(separator:" ")
        Logger(subsystem:identifier,category:"update").notice("\(line,privacy:.public)")
        defaults.set(line,forKey:resultKey)
    }

    final class StopFlag: @unchecked Sendable {
        private let lock=NSLock()
        private var value=false
        func set() { lock.lock();value=true;lock.unlock() }
        var isSet:Bool { lock.lock();defer { lock.unlock() };return value }
    }

    static func installDelta(_ offer:Offer, _ update:AvailableUpdate, over app:URL, team:String,
                             identifier:String, work:URL,
                             progress:@escaping @Sendable (Double) -> Void, seams:Seams) async throws {
        let fm=FileManager.default, defaults=seams.defaults
        let from=installedVersion(app) ?? ""
        guard offer.from == from,offer.to == update.version else { throw BunniDeltaError(code:"delta_wrong_app",at:"offer") }
        let pair="\(from)>\(update.version)"
        let room=work.deletingLastPathComponent().appendingPathComponent("update-delta")
        // A try that never finished (the app was killed mid-build) left its patch and scratch here: none is used again.
        guard defaults.string(forKey:attemptKey) != pair else {
            try? fm.removeItem(at:room)
            throw BunniDeltaError(code:"delta_previous_attempt",at:pair)
        }
        let file=room.appendingPathComponent("\(offer.sha256).delta1"), scratch=room.appendingPathComponent("scratch")
        try? fm.createDirectory(at:room,withIntermediateDirectories:true)
        let keep=file.lastPathComponent+".part"
        for item in (try? fm.contentsOfDirectory(at:room,includingPropertiesForKeys:[.contentModificationDateKey])) ?? [] {
            if item.lastPathComponent == keep,
               let date=(try? item.resourceValues(forKeys:[.contentModificationDateKey]))?.contentModificationDate,
               Date().timeIntervalSince(date)<7*86400 { continue }
            try? fm.removeItem(at:item)
        }
        var downloaded=false, staged:URL?=nil
        do {
            try await BunniDownload.fetch(offer.url,to:file,size:offer.size,sha256:offer.sha256) { progress($0*0.25) }
            downloaded=true
            let patch=try BunniDelta.open(file)
            guard patch.header.identifier == identifier,patch.header.from == from,patch.header.to == update.version else {
                throw BunniDeltaError(code:"delta_wrong_app",at:"header")
            }
            if patch.header.entries.contains(where:{ $0.gzip != nil }),
               defaults.string(forKey:gzipKey) == ProcessInfo.processInfo.operatingSystemVersionString {
                throw BunniDeltaError(code:"delta_gzip_unsupported")
            }
            try? fm.removeItem(at:scratch)
            try fm.createDirectory(at:scratch,withIntermediateDirectories:true)
            try checkSpace(patch,app:app,room:room)
            defaults.set(pair,forKey:attemptKey)
            CFPreferencesAppSynchronize(kCFPreferencesCurrentApplication)
            // Stale staging from an earlier attempt (either path), then the full path's own name for the new bundle.
            let parent=app.deletingLastPathComponent(), name=app.deletingPathExtension().lastPathComponent
            let stale="^\\."+NSRegularExpression.escapedPattern(for:name)+" .+\\.app$"
            for item in (try? fm.contentsOfDirectory(atPath:parent.path)) ?? [] where item.range(of:stale,options:.regularExpression) != nil {
                try? fm.removeItem(at:parent.appendingPathComponent(item))
            }
            let target=parent.appendingPathComponent(".\(name) \(update.version).app")
            staged=target
            let flag=StopFlag(), deadline=Date().addingTimeInterval(budget), entry=seams.entry
            try await withTaskCancellationHandler {
                try await Task.detached(priority:.userInitiated) {
                    try BunniDelta.checkBase(patch,base:app)
                    try BunniDelta.build(patch,base:app,staged:target,scratch:scratch,progress:{ progress(0.25+$0*0.67) },
                                         stop:{ flag.isSet || Date()>deadline },entry:entry)
                }.value
            } onCancel: { flag.set() }
            do { try seams.verify(target,team,identifier,update.version) } catch {
                throw BunniDeltaError(code:"delta_signature_invalid")
            }
            // Flush the volume before the swap, so a power loss right after it finds the new files on disk.
            let plist=Darwin.open(target.appendingPathComponent("Contents/Info.plist").path,O_RDONLY)
            if plist >= 0 { _ = fcntl(plist,F_FULLFSYNC);_ = Darwin.close(plist) }
            try Task.checkCancellation()
            do { _ = try fm.replaceItemAt(app,withItemAt:target) } catch { throw BunniDeltaError(code:"delta_swap_failed") }
            staged=nil
            defaults.removeObject(forKey:attemptKey)
            try? fm.removeItem(at:room)
            progress(1)
        } catch {
            if let staged { try? fm.removeItem(at:staged) }
            try? fm.removeItem(at:scratch)
            if downloaded { try? fm.removeItem(at:file) }
            if (error as? BunniDeltaError)?.code == "delta_gzip_mismatch" {
                defaults.set(ProcessInfo.processInfo.operatingSystemVersionString,forKey:gzipKey)
            }
            // A cancel is not a failure: the next try may use the patch again.
            if Task.isCancelled || error is CancellationError { defaults.removeObject(forKey:attemptKey) }
            throw error
        }
    }

    /// Room for the new files beside the app and for the inflated engine in the cache (both when one volume).
    static func checkSpace(_ patch:BunniDelta.Patch, app:URL, room:URL) throws {
        let parent=app.deletingLastPathComponent()
        let values=try? parent.resourceValues(forKeys:[.volumeSupportsFileCloningKey,.volumeAvailableCapacityForImportantUsageKey])
        let need=BunniDelta.space(patch,cloning:values?.volumeSupportsFileCloning == true)
        let margin:Int64=64<<20
        var a=stat(), b=stat()
        let oneVolume=stat(parent.path,&a) == 0 && stat(room.path,&b) == 0 && a.st_dev == b.st_dev
        let free=values?.volumeAvailableCapacityForImportantUsage ?? 0
        if oneVolume {
            guard free >= need.staged+need.scratch+2*margin else { throw BunniDeltaError(code:"delta_no_space",at:"app") }
        } else {
            let cache=(try? room.resourceValues(forKeys:[.volumeAvailableCapacityForImportantUsageKey]))?.volumeAvailableCapacityForImportantUsage ?? 0
            guard free >= need.staged+margin else { throw BunniDeltaError(code:"delta_no_space",at:"app") }
            guard cache >= need.scratch+margin else { throw BunniDeltaError(code:"delta_no_space",at:"cache") }
        }
    }
}

enum BunniDownload {
    /// Resumable, atomic download: `<file>.part` grows, is checked (size, SHA-256), then renamed to `file`.
    static func fetch(_ url:URL, to file:URL, size:Int64, sha256:String,
                      progress:@escaping @Sendable (Double) -> Void) async throws {
        try await fetch(url,to:file,size:size,sha256:sha256,configuration:.ephemeral,pause:2,progress:progress)
    }
    static func fetch(_ url:URL, to file:URL, size:Int64, sha256:String, configuration:URLSessionConfiguration, pause:Double,
                      progress:@escaping @Sendable (Double) -> Void) async throws {
        let fm=FileManager.default
        if length(file) == size,(try? BunniDelta.sha256(of:file)) == sha256 { progress(1);return }
        let part=URL(fileURLWithPath:file.path+".part")
        var retries=0, restarted=false
        while true {
            var have=length(part) ?? 0
            if have >= size { try? fm.removeItem(at:part);have=0 }
            var request=URLRequest(url:url,cachePolicy:.reloadIgnoringLocalCacheData,timeoutInterval:30)
            request.setValue("application/octet-stream",forHTTPHeaderField:"Accept")
            request.setValue(Brand.name,forHTTPHeaderField:"User-Agent")
            if have>0 { request.setValue("bytes=\(have)-",forHTTPHeaderField:"Range") }
            let receiver=Receiver(part:part,have:have,size:size,progress:progress)
            let session=URLSession(configuration:configuration,delegate:receiver,delegateQueue:nil)
            let task=session.dataTask(with:request)
            let outcome:Receiver.Outcome=await withTaskCancellationHandler {
                await withCheckedContinuation { continuation in
                    receiver.start(continuation)
                    task.resume()
                }
            } onCancel: { task.cancel() }
            session.finishTasksAndInvalidate()
            if Task.isCancelled { throw CancellationError() }
            switch outcome {
            case .finished: break
            case .rangeRefused where !restarted:
                restarted=true;try? fm.removeItem(at:part);continue
            case .dropped where retries<2:
                retries+=1
                try await Task.sleep(nanoseconds:UInt64(pause*1_000_000_000))
                continue
            case .tooLong:
                try? fm.removeItem(at:part)
                throw BunniDeltaError(code:"delta_hash_mismatch",at:"size")
            default:
                throw BunniDeltaError(code:"delta_download_failed",at:outcome.token)
            }
            guard length(part) == size,(try? BunniDelta.sha256(of:part)) == sha256 else {
                try? fm.removeItem(at:part)
                throw BunniDeltaError(code:"delta_hash_mismatch")
            }
            try? fm.removeItem(at:file)
            guard Darwin.rename(part.path,file.path) == 0 else { throw BunniDelta.ioFailure("patch") }
            progress(1)
            return
        }
    }
    static func length(_ file:URL) -> Int64? {
        var info=stat()
        guard lstat(file.path,&info) == 0,info.st_mode & S_IFMT == S_IFREG else { return nil }
        return Int64(info.st_size)
    }

    /// Writes what one request receives to the `.part` file: appended after a 206 that starts where it ends, from the
    /// start after a 200 (or a file: URL).
    final class Receiver: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        enum Outcome: Equatable {
            case finished, rangeRefused, dropped, tooLong, failed(Int)
            var token:String { if case .failed(let status)=self { return String(status) };return String(describing:self) }
        }
        let part:URL, have:Int64, size:Int64, progress:@Sendable (Double) -> Void
        private let lock=NSLock()
        private var continuation:CheckedContinuation<Outcome,Never>?
        private var handle:FileHandle?
        private var decided=false, written:Int64=0, outcome:Outcome?=nil

        init(part:URL, have:Int64, size:Int64, progress:@escaping @Sendable (Double) -> Void) {
            self.part=part;self.have=have;self.size=size;self.progress=progress
        }
        func start(_ continuation:CheckedContinuation<Outcome,Never>) { lock.lock();self.continuation=continuation;lock.unlock() }

        /// Where the body goes, from the response: nil when the request failed.
        private func prepare(_ response:URLResponse?) -> Outcome? {
            var offset:Int64=0
            if let http=response as? HTTPURLResponse {
                switch http.statusCode {
                case 200: offset=0
                case 206:
                    let range=http.value(forHTTPHeaderField:"Content-Range") ?? ""
                    guard have>0,range.hasPrefix("bytes \(have)-") else { return .failed(206) }
                    offset=have
                case 416: return .rangeRefused
                default: return .failed(http.statusCode)
                }
            }
            if offset == 0 {
                try? FileManager.default.removeItem(at:part)
                guard FileManager.default.createFile(atPath:part.path,contents:nil) else { return .failed(-1) }
            }
            guard let handle=try? FileHandle(forWritingTo:part) else { return .failed(-1) }
            do { try handle.truncate(atOffset:UInt64(offset));try handle.seekToEnd() } catch { return .failed(-1) }
            self.handle=handle;written=offset
            return nil
        }
        func urlSession(_ session:URLSession, dataTask:URLSessionDataTask, didReceive data:Data) {
            lock.lock();defer { lock.unlock() }
            guard outcome == nil else { return }
            if !decided {
                decided=true
                if let refused=prepare(dataTask.response) { outcome=refused;dataTask.cancel();return }
            }
            guard written+Int64(data.count) <= size else { outcome = .tooLong;dataTask.cancel();return }
            do { try handle?.write(contentsOf:data) } catch { outcome = .failed(-1);dataTask.cancel();return }
            written+=Int64(data.count)
            progress(Double(written)/Double(max(size,1)))
        }
        func urlSession(_ session:URLSession, task:URLSessionTask, didCompleteWithError error:Error?) {
            lock.lock()
            if outcome == nil {
                if let error {
                    let dropped:Set<URLError.Code>=[.networkConnectionLost,.timedOut,.notConnectedToInternet,.cannotConnectToHost]
                    outcome=(error as? URLError).map { dropped.contains($0.code) ? .dropped : .failed($0.code.rawValue) } ?? .failed(-1)
                } else if !decided {
                    decided=true
                    outcome=prepare(task.response) ?? .finished
                } else { outcome = .finished }
            }
            try? handle?.close();handle=nil
            let result=outcome ?? .failed(-1), waiting=continuation
            continuation=nil
            lock.unlock()
            waiting?.resume(returning:result)
        }
    }
}

/// What the update sheet shows as the download size: the patch's when one will be used, else the disk image's.
@MainActor @Observable final class BunniDeltaOffer {
    static let shared=BunniDeltaOffer()
    private(set) var sizes:[String:Int64]=[:]
    @ObservationIgnored private var looked:[String:Date]=[:]

    /// Once per version per 10 minutes; gives up after 5 s with the disk image's size.
    func look(_ update:AvailableUpdate?) async {
        guard let update else { return }
        if let last=looked[update.version],Date().timeIntervalSince(last)<600 { return }
        looked[update.version]=Date()
        let app=Bundle.main.bundleURL
        let found:Int64?=await withTaskGroup(of:Int64?.self) { group in
            group.addTask {
                let defaults=UserDefaults.standard
                guard BunniUpdate.allowed(app,defaults:defaults),let from=BunniUpdate.installedVersion(app),
                      defaults.string(forKey:BunniUpdate.attemptKey) != "\(from)>\(update.version)" else { return nil }
                return await BunniUpdate.fetchOffer(for:update,from:from)?.size
            }
            group.addTask { try? await Task.sleep(nanoseconds:5_000_000_000);return nil }
            let first=await group.next() ?? nil
            group.cancelAll()
            return first
        }
        sizes[update.version]=found ?? update.size
    }
}
